//! The coding loop — `builtin.coder`'s engine on the Coding page: ONE open
//! agent loop over the coder's toolset.
//!
//! The supervisor's plan-then-execute shape cannot write code: a step's
//! arguments are fixed before any tool has run, `code_edit` refuses a file
//! this run has not read (`enforce_seen_lines`), and no round exists where
//! the model sees a result and decides the next move. This module is the
//! loop the Coding page runs instead — the same open shape as the upstream
//! oh-my-pi agent loop (`agent-loop.ts::runLoopBody`): model → tool call(s) →
//! results → repeat, until the model answers in prose or a limit stops it.
//!
//! Every piece is an existing seam:
//! - the model call is the shared one-shot reason seam (cloud pool first,
//!   on-device engine as the last candidate) with live token deltas — prose
//!   streams to the UI while the round generates ([`ProseDeltaFilter`] holds
//!   back everything from the ```tool marker on);
//! - the tool protocol is [`kawai_agent::parse_tool_calls`]'s taught ```tool
//!   fence — ONE call per round, or SEVERAL when every call is read-only
//!   (those dispatch concurrently; any write call forces in-order dispatch);
//! - the tools are `code_tools::code_toolset` — the SAME workspace-bound set
//!   the supervisor dispatches, so the path jail, the shared `EditStore`
//!   (read → edit provenance + undo pre-images) and every envelope the view
//!   registry renders stay one implementation.
//!
//! Bounds: rounds, wall clock, a per-round model timeout, and a bounded
//! transcript. When the transcript overflows its budget, the steps older
//! than the kept window are folded into an LLM summary (one summarizer call,
//! a `Compacted` event reports it) — elision alone remains the fallback when
//! no summarizer is reachable. Limits have two presets: a cloud pool gets a
//! large window, an on-device model a small one instead of overflowing
//! mid-run.
//!
//! Continuity: every settled turn (finish AND model error) persists into the
//! per-user `code_runs` table keyed by a run id the page supplies to
//! continue; `code_get_latest_run` reloads it, so a follow-up prompt starts
//! from what the earlier turns did.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::Stream;
use kawai_tools::{ToolDefinition, ToolSet};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

use crate::logic::code;

/// Agent Observability role for every loop round (the grouping key in the UI).
pub const AGENT_ROLE: &str = "kawai-coder";

/// Rounds a `code_subagent` child run may take, regardless of tier.
pub const SUBAGENT_MAX_ROUNDS: usize = 8;

/// Wall-clock budget of one `code_subagent` child run.
pub const SUBAGENT_BUDGET: Duration = Duration::from_secs(5 * 60);

/// Cap on the tool output carried by a `toolResult` event (the UI card). The
/// model-facing cap is per-limit (`result_chars`); this one only bounds the
/// wire payload.
pub const EVENT_OUTPUT_CHARS: usize = 16_000;

/// Cap on one tool's description inside the system prompt.
const DESCRIPTION_MAX_CHARS: usize = 1_400;

/// Tools a reply may batch concurrently: pure reads with no shared mutable
/// state. A reply containing ANY other call (code_edit, code_write,
/// code_shell, or a foreign name) dispatches strictly in order.
const READ_ONLY_TOOLS: &[&str] = &["code_read", "code_outline", "code_grep", "code_glob", "code_ast_grep"];

/// Compaction: when the transcript overflows its budget, the steps older
/// than this many newest ones are folded into one summary.
const KEEP_FULL_STEPS: usize = 4;
/// Minimum steps that must sit OLDER than the kept window before a
/// summarizer call is spent (a fold of one or two steps costs more than the
/// characters it saves).
const COMPACT_MIN_STEPS: usize = 4;
/// Vibe verification gate: prose answers held while files remain unread
/// before the loop reads them itself (`FORCED_VERIFY_HOLDS`-th hold
/// dispatches the `code_read`s on the director's behalf). One free compliance
/// round first — a compliant director never feels this.
const FORCED_VERIFY_HOLDS: usize = 2;
/// Cap on the stored summary text.
const SUMMARY_MAX_CHARS: usize = 1_600;
/// Cap on a persisted tool record's args.
const RECORD_ARGS_MAX_CHARS: usize = 2_000;

/// System-prompt tail: the protocol the model must follow.
const PROTOCOL: &str = "\
## Calling tools
You have the tools listed below. To call one, reply with ONLY fenced block(s):

```tool
{\"tool\": \"<name>\", \"args\": { ... }}
```

Rules:
- You MAY emit SEVERAL ```tool blocks in ONE reply to batch independent calls — but only tools that merely READ (code_read, code_outline, code_grep, code_glob, code_ast_grep) may be batched. A reply containing a write call (code_edit, code_write, code_ast_edit, code_shell) must carry exactly that one call.
- The results arrive as \"STEPS SO FAR\"; then decide the next move.
- `args` must match the tool's argument schema. A malformed call costs a round — read the error and fix the call.
- Intent: every call should carry `\"intent\"` inside `args` — a capitalized 2–6-word present-participle label of what the call is doing (e.g. \"Reading model role settings\", \"Running type check\"). It is shown on the tool card, not passed to the tool.
- Direct entry: when the request names a file, read it first. When it names a symbol or command, search for that symbol or run that command directly — do not spend a turn on exploratory `ls`, `find`, or broad repo scans.
- Single-pass edits: batch every known edit, including tests that assert a value or symbol you changed, into one call. Never re-read or grep a file just to confirm an edit.
- Every file you edit must have been read in this conversation first.

<critical>
- NEVER use `code_shell` (sed -i, patch, python, `cat >`) to edit project files — use `code_edit`/`code_write` so the user can review and undo every diff.
- When the change has a check (typecheck, compile, lint, tests), verify it through `code_shell` and claim only what you actually observed. Never report a pass you did not see.
- NEVER `grep`/`glob` for `AGENTS.md`, `CLAUDE.md`, `.cursorrules` or similar context files — they are already in your context; others are noise.
</critical>

When the goal is finished (or cannot proceed), reply with your final answer and NO ```tool block — that ends the run. Length and shape follow the ask: a small fix gets a couple of sentences, a broad question gets the full structured answer. Markdown — headings, tables, fenced code — is welcome in the final answer.";

/// Per-run placeholders for the transcript header.
const GOAL_HEADER: &str = "GOAL:\n";
const STEPS_HEADER: &str = "\n\nSTEPS SO FAR (oldest first; results may be elided):\n";

/// System prompt for the compaction summarizer — a SECOND model call, never
/// part of the loop's rounds.
const SUMMARIZER_SYSTEM: &str = "\
You compress the earlier steps of a coding-agent transcript into a digest that \
replaces them for the next rounds. Keep: every file path touched and what was \
done to it, key findings (paths, symbols, line numbers, error messages), \
decisions taken, and anything unresolved. Bullet points, factual, no preamble. \
Reply with ONLY the digest.";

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
    /// Characters of the rendered PREVIOUS TURNS block fed each round.
    pub history_chars: usize,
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
                history_chars: 32_000,
            }
        } else {
            Self {
                max_rounds: 8,
                budget: Duration::from_secs(10 * 60),
                round_timeout: Duration::from_secs(600),
                transcript_chars: 14_000,
                result_chars: 2_500,
                history_chars: 2_000,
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
    /// Prose streamed live from the model before the round completes —
    /// everything from the ```tool marker on is suppressed (the reply is a
    /// call, not prose). The final `answer` event stays authoritative.
    TextDelta { text: String },
    /// A completed ```tool fence became parseable WHILE the model was still
    /// generating (omp's streaming call preview — the device tier spends
    /// seconds typing a call, and this fills that dead air with the pending
    /// edit). One event per completed fence, in reply order; the real
    /// `toolCall` (full args, post-parse) supersedes it. Preview-only: the
    /// run never dispatches from this event.
    ToolPreview {
        index: usize,
        tool: String,
        args: String,
    },
    /// Provider reasoning preview (cloud tier) — a trailing slice capped at
    /// ~16,000 chars with REPLACE semantics: each event carries the full
    /// retained tail, throttled to at most one per 800 ms plus a final
    /// flush when content starts. Cleared when the next round opens.
    Thinking { text: String },
    /// Live progress from a Vibe worker while a `vibe_spawn`/`vibe_send` call
    /// executes (`worker` = worker id, `kind` = `text` | `tool` | `preview` |
    /// `thinking`, `text` = bounded tail). Replaces the previous tail for that
    /// worker; the real `toolResult` (flat `code_vibe_*` envelope) settles it.
    VibeProgress {
        worker: String,
        kind: String,
        text: String,
    },
    /// The model called one tool (the run dispatches it next). `intent` is the
    /// optional 2–6-word label the call carried, lifted out of `args` before
    /// dispatch so card chrome can title the step without parsing JSON.
    ToolCall {
        id: String,
        tool: String,
        args: String,
        intent: Option<String>,
    },
    /// One model round completed — the run's cumulative provider usage plus
    /// the context size the round actually SENT (the rendered task, chars)
    /// against the tier's transcript budget. The status line reads this;
    /// it carries no new capability, only metering visibility.
    Usage {
        input_tokens: u64,
        output_tokens: u64,
        context_chars: usize,
        max_context_chars: usize,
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
    /// The `code_ask` tool is waiting on the user: the UI renders an
    /// interactive question card and answers via `code_answer_ask`.
    Ask {
        ask_id: String,
        question: String,
        options: Vec<String>,
    },
    /// The model's final answer — the run ends right after this.
    Answer { text: String },
    /// Older steps were folded into an LLM summary to keep the transcript
    /// inside its budget (`summarized` = number of steps folded).
    Compacted { summarized: usize },
    /// Terminal success. `stop_reason`: `answered` | `maxRounds` |
    /// `timeBudget` | `cancelled`. `input_tokens`/`output_tokens` are the
    /// provider-reported usage summed over the turn's model calls (zeros on
    /// the on-device tier or when a provider reports none).
    Finished {
        stop_reason: String,
        rounds: usize,
        tool_calls: usize,
        files: Vec<String>,
        elapsed_ms: u64,
        input_tokens: u64,
        output_tokens: u64,
    },
    /// Terminal failure (no model reachable, model call failed).
    Error { message: String },
}

/// One tool execution persisted with a turn (`code_runs.turns[].tools[]`) —
/// the shape the Coding page re-renders from `code_get_latest_run`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeRunToolRecord {
    pub tool: String,
    pub args: String,
    pub ok: bool,
    pub elapsed_ms: u64,
    pub output: String,
    /// Optional call intent (lifted out of args). Older persisted turns lack
    /// the field — absent reads as `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<String>,
}

/// One workspace path a turn touched, with the created flag that decides
/// `code_revert`'s mode (a created file is deleted, an edited one restored).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFileInfo {
    pub path: String,
    pub created: bool,
}

/// One completed run inside a coding session. `answer` is the model's closing
/// prose; `error` is set only when the run failed (a turn never carries both).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeRunTurn {
    pub goal: String,
    pub answer: Option<String>,
    pub error: Option<String>,
    pub stop_reason: String,
    pub rounds: usize,
    pub tools: Vec<CodeRunToolRecord>,
    pub changed_files: Vec<ChangedFileInfo>,
    /// The last round's provider reasoning preview (cloud tier). Older
    /// persisted turns deserialize with `None` — the field postdates them.
    #[serde(default)]
    pub thinking: Option<String>,
    /// Provider-reported token usage over the turn's model calls. Older
    /// persisted turns deserialize as zero.
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    /// Wall-clock duration of the turn. Older persisted turns deserialize
    /// as zero (the stats row hides the time when it is unknown).
    #[serde(default)]
    pub elapsed_ms: u64,
}

/// `code_get_latest_run` payload: the newest persisted run for a workspace.
/// `recap` is the journaled idle recap for the CURRENT number of turns (a
/// recap of an older turn count is stale and not returned).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeRunSnapshot {
    pub run_id: String,
    pub workspace_root: String,
    pub turns: Vec<CodeRunTurn>,
    #[serde(default)]
    pub recap: Option<String>,
}

/// The loop's only model seam: one stateless completion per round. The
/// production impl is [`RemoteCodeModel`]; tests script the replies.
/// One model reply plus the provider-reported usage for that call. On-device
/// completions report zero tokens (the local engine is unmetered).
#[derive(Debug, Clone)]
pub struct ModelReply {
    pub text: String,
    pub usage: remote_llm::RemoteUsage,
}

impl From<String> for ModelReply {
    fn from(text: String) -> Self {
        Self {
            text,
            usage: remote_llm::RemoteUsage::default(),
        }
    }
}

/// `on_delta` receives the reply's text chunks as they stream — the loop
/// forwards them as `TextDelta` events through [`ProseDeltaFilter`].
/// `on_thinking` receives the provider's reasoning preview (trailing slice,
/// replace semantics) — forwarded as `Thinking` events. The compaction
/// summarizer passes both as `None` (its output is not prose for the UI).
pub trait CodeModel: Send + Sync {
    fn complete<'a>(
        &'a self,
        system: &'a str,
        task: &'a str,
        on_delta: Option<&'a (dyn Fn(&str) + Send + Sync)>,
        on_thinking: Option<&'a (dyn Fn(&str) + Send + Sync)>,
    ) -> Pin<Box<dyn Future<Output = Result<ModelReply, String>> + Send + 'a>>;
}

/// The shared one-shot reason seam, bound to this run's user + conversation
/// for Agent Observability. Cloud pool first, on-device engine as the last
/// candidate; whole-pool exhaustion waits out the cooldown once. The first
/// attempt streams deltas; the recovery retry passes none, so a caller that
/// already painted first-attempt text never sees overlapping chunks.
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
        on_delta: Option<&'a (dyn Fn(&str) + Send + Sync)>,
        on_thinking: Option<&'a (dyn Fn(&str) + Send + Sync)>,
    ) -> Pin<Box<dyn Future<Output = Result<ModelReply, String>> + Send + 'a>> {
        let user_id = self.user_id.clone();
        let conversation_id = self.conversation_id.clone();
        Box::pin(async move {
            remote_llm::reason::reason_in_recovered_stream_usage(
                system,
                task,
                AGENT_ROLE,
                conversation_id,
                Some(user_id),
                on_delta,
                on_thinking,
            )
            .await
            .map(|(text, usage)| ModelReply { text, usage })
            .map_err(|e| e.to_string())
        })
    }
}

/// One step of the transcript as the model sees it next round.
#[derive(Debug, Clone)]
enum StepRecord {
    /// A dispatched call.
    Call {
        tool: String,
        args: String,
        result: String,
    },
    /// A malformed call that was answered with the parser's error.
    Malformed { result: String },
    /// Compaction product: an LLM summary replacing a span of older steps.
    /// Never elided — it IS the elision.
    Summary { text: String },
}

impl StepRecord {
    fn render_full(&self, index: usize, result_chars: usize) -> String {
        match self {
            StepRecord::Call { tool, args, result } => {
                let mut args = args.clone();
                cap_chars(&mut args, 600);
                format!(
                    "### step {index} · {tool}\nargs: {args}\nresult:\n{}\n",
                    cap_text(result, result_chars)
                )
            }
            StepRecord::Malformed { result } => {
                format!("### step {index} · (malformed call)\n{result}\n")
            }
            StepRecord::Summary { text } => {
                format!("### earlier steps · summary of the steps above\n{text}\n")
            }
        }
    }

    fn render_brief(&self, index: usize) -> String {
        match self {
            StepRecord::Call { tool, args, result } => {
                let mut args = args.clone();
                cap_chars(&mut args, 120);
                format!(
                    "### step {index} · {tool}({args}) → result elided ({} chars)",
                    result.chars().count()
                )
            }
            StepRecord::Malformed { .. } => format!("### step {index} · (malformed call)"),
            StepRecord::Summary { .. } => self.render_full(index, usize::MAX),
        }
    }
}

/// What one run leaves behind. `answer` is the model's closing prose;
/// `error` is set only when the run failed (no `Finished` follows an `Error`).
#[derive(Debug, Default)]
pub(crate) struct LoopOutcome {
    pub(crate) stop_reason: &'static str,
    pub(crate) rounds: usize,
    pub(crate) tool_calls: usize,
    pub(crate) files: Vec<String>,
    pub(crate) changed: Vec<ChangedFileInfo>,
    pub(crate) tools: Vec<CodeRunToolRecord>,
    pub(crate) answer: Option<String>,
    pub(crate) error: Option<String>,
    /// The last round's reasoning preview (cloud tier) — persisted on the
    /// turn so replay shows what the model was thinking. `None` when the
    /// model produced no reasoning (or the provider has no reasoning
    /// channel).
    thinking: Option<String>,
    /// Provider-reported token usage summed over every model call of the
    /// turn (round calls + compaction summarizer). Zeros on the on-device
    /// tier and when a provider reports none.
    pub(crate) input_tokens: u64,
    pub(crate) output_tokens: u64,
}

/// Workspace paths a code tool's envelope touched: `code_edit` lists them in
/// `files[].path` (never created — the edit engine patches existing files);
/// `code_write` names its target in `path` with `stats.created` deciding the
/// revert mode. Anything else (reads, searches, foreign envelopes)
/// contributes nothing.
fn changed_files(envelope: &str) -> Vec<ChangedFileInfo> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(envelope) else {
        return Vec::new();
    };
    match value.get("kind").and_then(|k| k.as_str()) {
        Some("code_write") => {
            let created = value
                .pointer("/stats/created")
                .and_then(|c| c.as_bool())
                .unwrap_or(false);
            value
                .get("path")
                .and_then(|p| p.as_str())
                .filter(|p| !p.is_empty())
                .map(|p| vec![ChangedFileInfo { path: p.to_string(), created }])
                .unwrap_or_default()
        }
        Some("code_edit") => value
            .get("files")
            .and_then(|f| f.as_array())
            .map(|files| {
                files
                    .iter()
                    .filter_map(|f| f.get("path").and_then(|p| p.as_str()))
                    .filter(|p| !p.is_empty())
                    .map(|p| ChangedFileInfo {
                        path: p.to_string(),
                        created: false,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        // Vibe workers edit the real workspace inside their own loop; the
        // director's `vibe_spawn`/`vibe_send` result carries their changed
        // files so the Coding rail, Undo and per-turn git checkpoint see them.
        Some("code_vibe_spawn" | "code_vibe_send") => value
            .get("changedFiles")
            .and_then(|f| f.as_array())
            .map(|files| {
                files
                    .iter()
                    .filter_map(|f| {
                        let path = f.get("path")?.as_str()?;
                        (!path.is_empty()).then(|| ChangedFileInfo {
                            path: path.to_string(),
                            created: f.get("created").and_then(|c| c.as_bool()).unwrap_or(false),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Paths a successful read-like tool call explicitly inspected — used by the
/// Vibe verification gate to clear pending files the director must read back.
fn verified_paths(tool: &str, args: &serde_json::Value) -> Vec<String> {
	if !matches!(tool, "code_read" | "code_outline" | "code_grep" | "code_ast_grep") {
		return Vec::new();
	}
	let mut out = Vec::new();
	if let Some(path) = args.get("path").and_then(|p| p.as_str()) {
		if !path.is_empty() {
			out.push(path.to_string());
		}
	}
	if let Some(paths) = args.get("paths").and_then(|p| p.as_array()) {
		for path in paths.iter().filter_map(|p| p.as_str()) {
			if !path.is_empty() {
				out.push(path.to_string());
			}
		}
	}
	out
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
/// total stays inside `limits.transcript_chars`. A compaction summary is
/// never elided — it is already the compact form.
fn render_task(goal: &str, steps: &[StepRecord], limits: &LoopLimits) -> String {
    let overhead = GOAL_HEADER.chars().count() + goal.chars().count() + STEPS_HEADER.chars().count();
    let budget = limits.transcript_chars.saturating_sub(overhead);
    let mut rendered: Vec<String> = vec![String::new(); steps.len()];
    let mut used = 0usize;
    for i in (0..steps.len()).rev() {
        let full = steps[i].render_full(i + 1, limits.result_chars);
        let len = full.chars().count();
        if matches!(steps[i], StepRecord::Summary { .. }) || used + len <= budget {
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

/// Header of the previous-turns block rendered ahead of the goal.
const HISTORY_HEADER: &str = "PREVIOUS TURNS (this coding session, oldest first):\n";

/// Render the persisted prior turns of this session so a follow-up prompt
/// starts from what the earlier runs did. Newest turns survive when the
/// block would overflow `max_chars`.
fn render_history(turns: &[CodeRunTurn], max_chars: usize) -> String {
    if turns.is_empty() {
        return String::new();
    }
    let mut rendered: Vec<String> = Vec::new();
    let mut used = HISTORY_HEADER.chars().count();
    // Per-answer cap tracks the budget: a roomy cloud budget carries real
    // prior answers, while the device budget keeps blocks that always fit
    // (a single block bigger than `max_chars` would render NO turns at all).
    let answer_cap = (max_chars / 8).max(700);
    for turn in turns.iter().rev() {
        let mut block = format!("### turn · goal: {}\n", cap_text(&turn.goal, 300));
        if let Some(answer) = &turn.answer {
            block.push_str(&format!("result: {}\n", cap_text(answer, answer_cap)));
        }
        if let Some(error) = &turn.error {
            block.push_str(&format!("error: {}\n", cap_text(error, 400)));
        }
        if !turn.changed_files.is_empty() {
            let paths: Vec<&str> = turn.changed_files.iter().map(|f| f.path.as_str()).collect();
            block.push_str(&format!("files changed: {}\n", paths.join(", ")));
        }
        if turn.tools.is_empty() && turn.answer.is_none() && turn.error.is_none() {
            block.push_str("(no steps completed)\n");
        }
        let len = block.chars().count() + 1;
        if used + len > max_chars {
            break;
        }
        used += len;
        rendered.push(block);
    }
    rendered.reverse();
    format!("{HISTORY_HEADER}{}\n\n", rendered.join("\n"))
}

/// Steps to fold when the transcript no longer fits its budget rendered in
/// full: everything older than the kept window — but only once
/// [`COMPACT_MIN_STEPS`] of them have piled up, so a summarizer call is
/// never spent on one or two lines. `None` → nothing to do (elision covers).
fn compaction_span(steps: &[StepRecord], goal: &str, limits: &LoopLimits) -> Option<usize> {
    if steps.len() < KEEP_FULL_STEPS + COMPACT_MIN_STEPS + 1 {
        return None;
    }
    let overhead = GOAL_HEADER.chars().count()
        + goal.chars().count()
        + STEPS_HEADER.chars().count();
    let budget = limits.transcript_chars.saturating_sub(overhead);
    let full: usize = steps
        .iter()
        .enumerate()
        .map(|(i, s)| s.render_full(i + 1, limits.result_chars).chars().count())
        .sum();
    if full <= budget {
        return None;
    }
    Some(steps.len() - KEEP_FULL_STEPS)
}

/// Scan `text` from byte offset `scan` for COMPLETED ```tool fences and
/// return `(resume offset, inside an open fence, bodies so far)` — the
/// bodies of every fence completing at or after `scan`, in order. An
/// unterminated trailing fence is not reported; `inside` says the resume
/// point sits INSIDE it, so the next delta's call (with the same offset)
/// looks for its closer instead of a new opener — a fence completed across
/// deltas is caught then. Opener semantics mirror the parser (ASCII
/// case-insensitive ```tool); the closer is the first literal ```.
fn scan_fences(text: &str, scan: usize, inside: bool) -> (usize, bool, Vec<String>) {
    let bytes = text.as_bytes();
    let mut bodies = Vec::new();
    let mut cursor = scan.min(text.len());
    // True when `cursor` sits inside a fence whose closer has not arrived
    // yet — the caller resumes with the previous call's flag.
    let mut inside = inside;
    loop {
        if !inside {
            let mut i = cursor;
            let mut opener = None;
            while i + 7 <= bytes.len() {
                if &bytes[i..i + 3] == b"```" && bytes[i + 3..i + 7].eq_ignore_ascii_case(b"tool") {
                    opener = Some(i);
                    break;
                }
                i += 1;
            }
            let Some(start) = opener else {
                return (cursor, false, bodies);
            };
            cursor = start + 7;
            inside = true;
        }
        let Some(end_rel) = text[cursor..].find("```") else {
            // Fence still open — resume at the body head next time.
            return (cursor, true, bodies);
        };
        bodies.push(text[cursor..cursor + end_rel].trim().to_string());
        cursor += end_rel + 3;
        inside = false;
    }
}

/// Tolerant parse of one fence body into `(tool, args JSON text)` for the
/// streaming preview — mirrors the parser's tolerance (an info-string line
/// before the JSON is dropped) but stays silent on anything unparsable or
/// without a `tool` name: a half-typed body that later completes will have
/// been scanned as one fence only after its closer arrives, and a malformed
/// one is the repair round's business, not the preview's.
fn preview_call(body: &str) -> Option<(String, String)> {
    let json_from = body.find('{')?;
    let value: serde_json::Value = serde_json::from_str(body[json_from..].trim()).ok()?;
    let tool = value.get("tool")?.as_str()?.to_string();
    Some((tool, value.to_string()))
}

/// Run the compaction summarizer over `fold` steps and return the digest
/// text. Falls back to the loop's elision on any failure (timeout, model
/// error, empty reply) — the caller leaves the steps untouched then.
async fn compact<M: CodeModel + ?Sized>(
    model: &M,
    steps: &[StepRecord],
    limits: &LoopLimits,
) -> Result<(String, remote_llm::RemoteUsage), String> {
    let mut body = String::new();
    for (i, step) in steps.iter().enumerate() {
        body.push_str(&step.render_full(i + 1, limits.result_chars));
    }
    cap_chars(&mut body, limits.transcript_chars.min(24_000));
    let task = format!("Summarize these earlier coding steps:\n\n{body}");
    match tokio::time::timeout(limits.round_timeout, model.complete(SUMMARIZER_SYSTEM, &task, None, None))
        .await
    {
        Ok(Ok(reply)) => {
            let text = kawai_agent::strip_markers(&reply.text).trim().to_string();
            if text.is_empty() {
                Err("summarizer returned nothing".to_string())
            } else {
                Ok((cap_text(&text, SUMMARY_MAX_CHARS), reply.usage))
            }
        }
        Ok(Err(message)) => Err(message),
        Err(_) => Err("summarizer timed out".to_string()),
    }
}

/// Streams prose deltas to the UI while holding back the tool-call protocol:
/// once the ```tool opener appears in the reply, everything from it on is
/// suppressed (that reply is a call, not prose — the parsed call and its
/// result become the cards). Holds a small tail back so a marker split
/// across deltas is still caught. The final `answer` event always carries
/// the authoritative text, so an over-eager hold costs nothing; past
/// [`ProseDeltaFilter::MAX_STREAM_CHARS`] the filter stops forwarding (the
/// answer event still delivers everything).
struct ProseDeltaFilter {
    suppressed: bool,
    pending: String,
    emitted_chars: usize,
}

impl ProseDeltaFilter {
    const MARKER: &str = "```tool";
    const MAX_STREAM_CHARS: usize = EVENT_OUTPUT_CHARS;

    fn new() -> Self {
        Self {
            suppressed: false,
            pending: String::new(),
            emitted_chars: 0,
        }
    }

    /// Fold one delta in; returns the prose span to emit, or `None` when
    /// nothing should reach the UI.
    fn push(&mut self, delta: &str) -> Option<String> {
        if self.suppressed {
            return None;
        }
        self.pending.push_str(delta);
        if let Some(pos) = self.pending.find(Self::MARKER) {
            self.suppressed = true;
            let out = byte_of_char(&self.pending, pos);
            let prefix = self.pending[..out].to_string();
            self.pending.clear();
            return self.emit(prefix);
        }
        // Keep the last (MARKER.len - 1) chars pending — they may be the
        // start of a marker completed by the NEXT delta.
        let chars = self.pending.chars().count();
        let keep = Self::MARKER.len() - 1;
        if chars > keep {
            let boundary = byte_of_char(&self.pending, chars - keep);
            let prefix = self.pending[..boundary].to_string();
            self.pending.drain(..boundary);
            return self.emit(prefix);
        }
        None
    }

    fn emit(&mut self, text: String) -> Option<String> {
        if text.is_empty() {
            return None;
        }
        self.emitted_chars += text.chars().count();
        if self.emitted_chars > Self::MAX_STREAM_CHARS {
            self.suppressed = true;
            return None;
        }
        Some(text)
    }
}

/// Byte offset of the `n`th char (or `s.len()` when shorter).
fn byte_of_char(s: &str, n: usize) -> usize {
    s.char_indices().nth(n).map(|(i, _)| i).unwrap_or(s.len())
}

/// The stable system prompt for one run: the coder persona, the workspace
/// fact, the tool-call protocol, the tier-budgeted project context (rule
/// files + workspace tree) and the tool manifest. Stable across every round
/// of the run, so the prompt prefix is cache-friendly.
pub(crate) fn render_system(
    root: &Path,
    definitions: &[ToolDefinition],
    budget: super::code_context::ContextBudget,
) -> String {
    render_system_with_persona(root, code_tools::agent::definition().persona.trim(), definitions, budget)
}

/// Same stable protocol/context/tool manifest as [`render_system`], with an
/// explicit persona override (Vibe director mode replaces the direct coder
/// persona so the model never tries to call write tools it does not have).
pub(crate) fn render_system_with_persona(
    root: &Path,
    persona: &str,
    definitions: &[ToolDefinition],
    budget: super::code_context::ContextBudget,
) -> String {
    let mut out = String::new();
    out.push_str(persona);
    out.push_str("\n\n## Workspace\nThe project root is `");
    out.push_str(&root.display().to_string());
    out.push_str(
        "`. Every `path` you pass to a tool is relative to it (or absolute inside it); \
         anything outside is refused.\n\n",
    );
    out.push_str(PROTOCOL);
    out.push_str("\n\n");
    let context = super::code_context::render_project_context(root, budget);
    if !context.is_empty() {
        out.push_str(&context);
        out.push('\n');
    }
    out.push_str("## Tools\n");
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

/// Compose the product-level web research tools (`web_search` / `web_read`)
/// onto a coding toolset. The tools live in the `webread` crate and are shared
/// with the supervisor agents; the `code-tools` crate itself stays offline.
/// Registration mirrors `agent_registry`: only when a fetch engine exists
/// (the Tauri webview engine is registered at startup, or the Cloudflare
/// fallback keys are compiled in). `user_id` namespaces the search cache.
pub(crate) fn with_web_tools(mut set: ToolSet, user_id: &str) -> ToolSet {
    if webread::any_engine() {
        set.add_tool(webread::WebReadTool(user_id.to_string()));
        set.add_tool(webread::WebSearchTool(user_id.to_string()));
    }
    set
}

/// Compose the cross-session memory tier for the coder: recall stored
/// preferences/facts/rules and deliberately save new ones (omp's retain/recall
/// parity). `memory_forget` is intentionally NOT exposed to the autonomous
/// coding loop — deleting user memories stays on the Memory UI. The frontend
/// already renders both outputs through the shared memory views.
pub(crate) fn with_memory_tools(mut set: ToolSet, user_id: &str) -> ToolSet {
    set.add_tool(kawai_memory::tools::MemorySearchTool(user_id.to_owned()));
    set.add_tool(kawai_memory::tools::MemorySaveTool(user_id.to_owned()));
    set
}

/// Compose the workspace-pinned `codegraph_explore` semantic search tool when
/// the opt-in `codegraph` feature is compiled. The sidecar itself reports
/// "not indexed" guidance for workspaces without a `.codegraph/` index.
#[cfg(feature = "codegraph")]
pub(crate) fn with_codegraph(mut set: ToolSet, workspace_root: &str) -> ToolSet {
    set.add_tool(crate::logic::codegraph::coding_tool::CodingCodegraphTool::new(
        workspace_root.to_string(),
    ));
    set
}

/// Lift the optional `intent` label out of a call's args before dispatch:
/// tools see only their schema fields and persisted args stay clean. Bounded
/// so a runaway string never bloats an event or a stored turn.
fn take_intent(args: &mut serde_json::Value) -> Option<String> {
    let map = args.as_object_mut()?;
    let raw = map.remove("intent")?;
    let text = raw.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    Some(cap_text(text, 120))
}

/// One tool execution with its wall-clock time, shared by the sequential and
/// the parallel dispatch path.
async fn timed_execute(
    toolset: &ToolSet,
    tool: &str,
    args: String,
) -> (u64, kawai_tools::ToolResult) {
    let before = Instant::now();
    let result = toolset.execute(tool, args).await;
    (before.elapsed().as_millis() as u64, result)
}

/// Run the open loop, reporting through `tx`. Returns the terminal outcome;
/// the caller emits `Finished`/`Error` from it. `history` (possibly empty)
/// is rendered ahead of the goal each round.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_loop<M: CodeModel + ?Sized>(
    model: &M,
    toolset: &ToolSet,
    system: &str,
    history: &str,
    goal: &str,
    limits: LoopLimits,
    token: &CancellationToken,
    tx: &UnboundedSender<CodeRunEvent>,
) -> LoopOutcome {
    let started = Instant::now();
    let mut steps: VecDeque<StepRecord> = VecDeque::new();
    let mut changed: BTreeMap<String, bool> = BTreeMap::new();
    // Vibe verification gate: files a worker changed that the director has not
    // yet read itself. Empty in direct mode (only vibe tools populate it).
    let mut pending_verify: BTreeSet<String> = BTreeSet::new();
    // Consecutive prose answers the gate held while `pending_verify` is
    // non-empty. Two holds in a row trip the forced verification below —
    // a dithering model must not burn every remaining round ignoring it.
    let mut verify_holds = 0usize;
    let mut tool_records: Vec<CodeRunToolRecord> = Vec::new();
    let mut rounds = 0usize;
    let mut tool_calls = 0usize;
    let mut input_tokens = 0u64;
    let mut output_tokens = 0u64;
    // steps.len() at the last FAILED compaction attempt — no retry until a
    // new step arrives, so a dead summarizer costs one call, not one per round.
    let mut compact_block_at: Option<usize> = None;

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
        // Compaction runs BEFORE the round's model call: an overflowing
        // transcript is folded into one summary (the summarizer is a second
        // model call, not a round); on failure elision covers this round.
        let contiguous = steps.make_contiguous();
        let fold = compaction_span(contiguous, goal, &limits).filter(|_| {
            compact_block_at.map(|at| contiguous.len() > at).unwrap_or(true)
        });
        if let Some(fold) = fold {
            match compact(model, &contiguous[..fold], &limits).await {
                Ok((summary, usage)) => {
                    input_tokens += usage.input_tokens;
                    output_tokens += usage.output_tokens;
                    steps.drain(0..fold);
                    steps.push_front(StepRecord::Summary { text: summary });
                    compact_block_at = None;
                    let _ = tx.send(CodeRunEvent::Compacted {
                        summarized: fold,
                    });
                    tracing::info!(
                        component = "code_run",
                        summarized = fold,
                        "transcript compacted"
                    );
                }
                Err(message) => {
                    tracing::warn!(
                        component = "code_run",
                        error = %message,
                        "compaction failed; elision covers"
                    );
                    compact_block_at = Some(steps.len());
                }
            }
        }
        rounds += 1;
        let _ = tx.send(CodeRunEvent::Round {
            index: rounds,
            max_rounds: limits.max_rounds,
        });
        let task = format!("{history}{}", render_task(goal, steps.make_contiguous(), &limits));
        // The round's streamed prose lands in the UI live; the filter holds
        // back everything from the ```tool marker on (a Mutex so the closure
        // stays Sync across the await).
        let filter = Mutex::new(ProseDeltaFilter::new());
        // Streaming call preview (omp parity): the fence body streams in
        // token by token, so scan the accumulated reply for COMPLETED
        // ```tool fences and emit one ToolPreview per new one. `(scan
        // offset, inside an open fence, fences emitted)` — resuming at the
        // scan offset keeps the per-delta cost proportional to the new bytes.
        let preview_state = Mutex::new((String::new(), 0usize, false, 0usize));
        let on_delta = |delta: &str| {
            if let Some(text) = filter.lock().unwrap().push(delta) {
                let _ = tx.send(CodeRunEvent::TextDelta { text });
            }
            let (buf, scan, inside, done) = &mut *preview_state.lock().unwrap();
            buf.push_str(delta);
            let (next, still_inside, bodies) = scan_fences(buf, *scan, *inside);
            for body in bodies {
                let Some((tool, args)) = preview_call(&body) else {
                    continue;
                };
                let _ = tx.send(CodeRunEvent::ToolPreview {
                    index: *done,
                    tool,
                    args: cap_text(&args, EVENT_OUTPUT_CHARS),
                });
                *done += 1;
            }
            *scan = next;
            *inside = still_inside;
        };
        let on_delta = &on_delta as &(dyn Fn(&str) + Send + Sync);
        // The round's reasoning preview: the shared tail doubles as the
        // persisted record (last writer wins; a fresh one each round).
        let thinking_tail = std::sync::Arc::new(Mutex::new(String::new()));
        let thinking_writer = std::sync::Arc::clone(&thinking_tail);
        let thinking_tx = tx.clone();
        let on_thinking = move |text: &str| {
            *thinking_writer.lock().unwrap() = text.to_string();
            let _ = thinking_tx.send(CodeRunEvent::Thinking { text: text.to_string() });
        };
        let on_thinking = &on_thinking as &(dyn Fn(&str) + Send + Sync);
        // The turn's persisted thinking: the tail's final state (None when
        // this round's model produced no reasoning preview).
        let last_thinking = || {
            let tail = thinking_tail.lock().unwrap().clone();
            (!tail.is_empty()).then_some(tail)
        };
        let reply = match tokio::time::timeout(
            limits.round_timeout,
            model.complete(system, &task, Some(on_delta), Some(on_thinking)),
        )
        .await
        {
            Err(_) => {
                return LoopOutcome {
                    stop_reason: "timeBudget",
                    rounds,
                    tool_calls,
                    files: changed.keys().cloned().collect(),
                    changed: changed.into_iter().map(|(path, created)| ChangedFileInfo { path, created }).collect(),
                    tools: tool_records,
                    answer: None,
                    error: Some(format!(
                        "the model call timed out after {}s",
                        limits.round_timeout.as_secs()
                    )),
                    thinking: last_thinking(),
                    input_tokens,
                    output_tokens,
                };
            }
            Ok(Err(message)) => {
                return LoopOutcome {
                    stop_reason: "modelError",
                    rounds,
                    tool_calls,
                    files: changed.keys().cloned().collect(),
                    changed: changed.into_iter().map(|(path, created)| ChangedFileInfo { path, created }).collect(),
                    tools: tool_records,
                    answer: None,
                    error: Some(message),
                    thinking: last_thinking(),
                    input_tokens,
                    output_tokens,
                };
            }
            Ok(Ok(reply)) => {
                input_tokens += reply.usage.input_tokens;
                output_tokens += reply.usage.output_tokens;
                // The round's context metering: cumulative usage plus the
                // size of the rendered task that just went to the model
                // (chars — the transcript budget's own unit).
                let _ = tx.send(CodeRunEvent::Usage {
                    input_tokens,
                    output_tokens,
                    context_chars: task.chars().count(),
                    max_context_chars: limits.transcript_chars,
                });
                reply.text
            }
        };

        let mut reply_calls = kawai_agent::parse_tool_calls(&reply);
        if reply_calls.is_none() && !pending_verify.is_empty() {
            // Vibe verification contract: the director may not answer until
            // it has read back every file a worker changed (omp's "verify
            // their claims by reading touched files"). Feed the omission
            // back as content for one more round instead of a false answer;
            // `max_rounds` still bounds a director that never complies.
            verify_holds += 1;
            if verify_holds < FORCED_VERIFY_HOLDS {
                let list: Vec<&str> = pending_verify.iter().map(String::as_str).collect();
                steps.push_back(StepRecord::Malformed {
                    result: format!(
                        "Vibe verification required before answering: call `code_read` on {} \
                         and confirm its contents first. Do not answer from the worker's report alone.",
                        list.join(", ")
                    ),
                });
                continue;
            }
            // Forced verification: the director twice answered prose without
            // reading back — exactly what a small model does until the round
            // cap. The loop dispatches the `code_read`s itself through the
            // same tool seam (real evidence, not a waived contract) and the
            // results clear `pending_verify` through `verified_paths` like
            // any director-issued read; the model sees the contents next
            // round and can settle.
            reply_calls = Some(Ok(pending_verify
                .iter()
                .map(|path| ("code_read".to_string(), serde_json::json!({ "path": path })))
                .collect::<Vec<_>>()));
        }
        match reply_calls {
            None => {
                let text = kawai_agent::strip_markers(&reply).trim().to_string();
                let _ = tx.send(CodeRunEvent::Answer { text: text.clone() });
                return LoopOutcome {
                    stop_reason: "answered",
                    rounds,
                    tool_calls,
                    files: changed.keys().cloned().collect(),
                    changed: changed.into_iter().map(|(path, created)| ChangedFileInfo { path, created }).collect(),
                    tools: tool_records,
                    answer: Some(text),
                    error: None,
                    thinking: last_thinking(),
                    input_tokens,
                    output_tokens,
                };
            }
            Some(Err(detail)) => {
                // One repair round: the parser's message is fed back as
                // content so the model can fix the call.
                steps.push_back(StepRecord::Malformed {
                    result: format!(
                        "your tool block could not be parsed: {detail}. Reply again with one \
                         valid ```tool block, or a final answer in prose."
                    ),
                });
            }
            Some(Ok(calls)) => {
                verify_holds = 0;
                // Lift each call's optional `intent` label out of its args
                // before the tool sees them; the label rides the events and
                // the persisted tool record instead.
                let calls: Vec<(String, serde_json::Value, Option<String>)> = calls
                    .into_iter()
                    .map(|(tool, mut args)| {
                        let intent = take_intent(&mut args);
                        (tool, args, intent)
                    })
                    .collect();
                // Assign ids first so the UI can pair events; reads-only
                // batches dispatch concurrently, everything else in order.
                let mut ids = Vec::with_capacity(calls.len());
                for _ in 0..calls.len() {
                    tool_calls += 1;
                    ids.push(format!("call-{tool_calls}"));
                }
                let all_read_only = calls
                    .iter()
                    .all(|(tool, _, _)| READ_ONLY_TOOLS.contains(&tool.as_str()));
                let parallel = all_read_only && calls.len() > 1;
                if parallel {
                    for ((tool, args, intent), id) in calls.iter().zip(&ids) {
                        let _ = tx.send(CodeRunEvent::ToolCall {
                            id: id.clone(),
                            tool: tool.clone(),
                            args: args.to_string(),
                            intent: intent.clone(),
                        });
                    }
                }
                let results: Vec<(u64, kawai_tools::ToolResult)> = if parallel {
                    futures_util::future::join_all(calls.iter().map(|(tool, args, _)| {
                        timed_execute(toolset, tool, args.to_string())
                    }))
                    .await
                } else {
                    let mut out = Vec::with_capacity(calls.len());
                    for ((tool, args, intent), id) in calls.iter().zip(&ids) {
                        let _ = tx.send(CodeRunEvent::ToolCall {
                            id: id.clone(),
                            tool: tool.clone(),
                            args: args.to_string(),
                            intent: intent.clone(),
                        });
                        out.push(timed_execute(toolset, tool, args.to_string()).await);
                    }
                    out
                };
                for (((tool, args, intent), id), (elapsed_ms, result)) in
                    calls.iter().zip(&ids).zip(results)
                {
                    let ok = result.is_success();
                    let body = kawai_agent::tool_result_body(&result);
                    let infos = changed_files(&body);
                    for info in &infos {
                        let entry = changed.entry(info.path.clone()).or_insert(false);
                        *entry = *entry || info.created;
                    }
                    if ok && matches!(tool.as_str(), "vibe_spawn" | "vibe_send") {
                        for info in &infos {
                            pending_verify.insert(info.path.clone());
                        }
                    } else if ok {
                        for path in verified_paths(tool, args) {
                            pending_verify.remove(&path);
                        }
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
                        id: id.clone(),
                        tool: tool.clone(),
                        ok,
                        elapsed_ms,
                        output: cap_text(&body, EVENT_OUTPUT_CHARS),
                    });
                    let mut record_args = args.to_string();
                    cap_chars(&mut record_args, RECORD_ARGS_MAX_CHARS);
                    tool_records.push(CodeRunToolRecord {
                        tool: tool.clone(),
                        args: record_args,
                        ok,
                        elapsed_ms,
                        output: cap_text(&body, EVENT_OUTPUT_CHARS),
                        intent: intent.clone(),
                    });
                    steps.push_back(StepRecord::Call {
                        tool: tool.clone(),
                        args: args.to_string(),
                        result: body,
                    });
                }
            }
        }
    };

    LoopOutcome {
        stop_reason,
        rounds,
        tool_calls,
        files: changed.keys().cloned().collect(),
        changed: changed
            .into_iter()
            .map(|(path, created)| ChangedFileInfo { path, created })
            .collect(),
        tools: tool_records,
        answer: None,
        error: None,
        // The cancelled/maxRounds exit: `thinking_tail` lives inside the
        // round body, so no reasoning preview survives here.
        thinking: None,
        input_tokens,
        output_tokens,
    }
}

/// Fresh run id without a uuid dep: nanosecond clock plus an atomic counter —
/// unique enough for one user's local DB.
fn new_run_id() -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("run-{now:x}-{n:02x}")
}

/// Load the persisted turns of one run — ONLY when the row belongs to the
/// same workspace (a run id from another workspace starts fresh, never
/// bleeds its history across roots). Missing row → empty history.
async fn load_run_turns(
    user_id: &str,
    run_id: &str,
    workspace_root: &str,
) -> Result<Vec<CodeRunTurn>, String> {
    let conn = kawai_db::db_connection(user_id)
        .await
        .map_err(|e| format!("open local db: {e}"))?;
    let mut rows = conn
        .query(
            "SELECT turns FROM code_runs WHERE id = ? AND workspace_root = ?",
            libsql::params![run_id, workspace_root],
        )
        .await
        .map_err(|e| format!("read run: {e}"))?;
    let Some(row) = rows.next().await.map_err(|e| format!("read run: {e}"))? else {
        return Ok(Vec::new());
    };
    let turns_json: String = row
        .get(0)
        .map_err(|e| format!("read run: {e}"))?;
    serde_json::from_str(&turns_json).map_err(|e| format!("decode run: {e}"))
}

/// Upsert one run's turns (finish AND model-error turns persist; a cancelled
/// run saves nothing). An existing id from another workspace is overwritten —
/// the page only sends run ids it loaded for the active root.
async fn save_run_turns(
    user_id: &str,
    run_id: &str,
    workspace_root: &str,
    turns: &[CodeRunTurn],
) -> Result<(), String> {
    let json = serde_json::to_string(turns).map_err(|e| format!("encode run: {e}"))?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let conn = kawai_db::db_connection(user_id)
        .await
        .map_err(|e| format!("open local db: {e}"))?;
    conn.execute(
        "INSERT INTO code_runs (id, workspace_root, turns, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?) \
         ON CONFLICT(id) DO UPDATE SET workspace_root = excluded.workspace_root, \
         turns = excluded.turns, updated_at = excluded.updated_at",
        libsql::params![run_id, workspace_root, json, now, now],
    )
    .await
    .map_err(|e| format!("save run: {e}"))?;
    Ok(())
}

/// The workspace a run-history op addresses: the explicit root, else the
/// active workspace (error when none is picked). The three run ops share it.
async fn resolve_run_root(user_id: &str, workspace_root: Option<String>) -> Result<String, String> {
    match workspace_root {
        Some(root) if !root.trim().is_empty() => Ok(root),
        _ => code::active_workspace_root(user_id)
            .await
            .ok_or_else(|| "no workspace picked — pick a project folder in the Coding tab first".to_string()),
    }
}

/// Decode one `code_runs` row into its snapshot (turns + the journaled recap
/// for its turn count). A decode failure is the caller's error.
async fn decode_snapshot(
    conn: &libsql::Connection,
    run_id: String,
    workspace_root: String,
    turns_json: String,
) -> Result<CodeRunSnapshot, String> {
    let turns: Vec<CodeRunTurn> =
        serde_json::from_str(&turns_json).map_err(|e| format!("decode run: {e}"))?;
    let recap = load_recap(conn, &run_id, turns.len() as i64).await.ok().flatten();
    Ok(CodeRunSnapshot {
        run_id,
        workspace_root,
        turns,
        recap,
    })
}

/// `code_get_latest_run`: the newest persisted run for `workspace_root` (the
/// active workspace when None) — the Coding page reloads its transcript from
/// this on open and after each settled run.
pub async fn latest_run(
    user_id: &str,
    workspace_root: Option<String>,
) -> Result<Option<CodeRunSnapshot>, String> {
    let root = resolve_run_root(user_id, workspace_root).await?;
    let conn = kawai_db::db_connection(user_id)
        .await
        .map_err(|e| format!("open local db: {e}"))?;
    let mut rows = conn
        .query(
            "SELECT id, workspace_root, turns FROM code_runs \
             WHERE workspace_root = ? ORDER BY updated_at DESC LIMIT 1",
            libsql::params![root.as_str()],
        )
        .await
        .map_err(|e| format!("read run: {e}"))?;
    let Some(row) = rows.next().await.map_err(|e| format!("read run: {e}"))? else {
        return Ok(None);
    };
    let run_id: String = row.get(0).map_err(|e| format!("read run: {e}"))?;
    let workspace_root: String = row.get(1).map_err(|e| format!("read run: {e}"))?;
    let turns_json: String = row.get(2).map_err(|e| format!("read run: {e}"))?;
    decode_snapshot(&conn, run_id, workspace_root, turns_json)
        .await
        .map(Some)
}

/// One past run in the session browser's list: facts flattened over the
/// run's turns (the turns JSON stays the source of truth — no summary
/// columns, so nothing can drift from the transcript).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeRunSummary {
    pub run_id: String,
    /// Row `updated_at` (ms epoch) — the list orders by it.
    pub updated_at: i64,
    /// The first turn's goal (what started the run).
    pub goal: String,
    pub turns: usize,
    pub tool_calls: usize,
    /// Distinct file paths touched across the run's turns.
    pub changed_files: usize,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub elapsed_ms: u64,
    /// The last turn's stop reason (`answered` | `maxRounds` | `timeBudget` |
    /// `modelError` | `stopped`).
    pub stop_reason: String,
    /// The last turn's error, when the run ended in one.
    pub error: Option<String>,
}

/// `code_list_runs`: the newest runs for `workspace_root` (the active
/// workspace when None), newest first. `limit` clamps to 1..=100 (default
/// 50). A row whose turns JSON no longer decodes is skipped, never fatal —
/// one corrupt row cannot hide the history.
pub async fn list_runs(
    user_id: &str,
    workspace_root: Option<String>,
    limit: Option<u32>,
) -> Result<Vec<CodeRunSummary>, String> {
    let root = resolve_run_root(user_id, workspace_root).await?;
    let cap = limit.unwrap_or(50).clamp(1, 100);
    let conn = kawai_db::db_connection(user_id)
        .await
        .map_err(|e| format!("open local db: {e}"))?;
    let mut rows = conn
        .query(
            "SELECT id, updated_at, turns FROM code_runs \
             WHERE workspace_root = ? ORDER BY updated_at DESC LIMIT ?",
            libsql::params![root.as_str(), i64::from(cap)],
        )
        .await
        .map_err(|e| format!("read runs: {e}"))?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(|e| format!("read runs: {e}"))? {
        let run_id: String = row.get(0).map_err(|e| format!("read runs: {e}"))?;
        let updated_at: i64 = row.get(1).map_err(|e| format!("read runs: {e}"))?;
        let turns_json: String = row.get(2).map_err(|e| format!("read runs: {e}"))?;
        let Ok(turns) = serde_json::from_str::<Vec<CodeRunTurn>>(&turns_json) else {
            continue;
        };
        let Some(first) = turns.first() else {
            continue;
        };
        let last = turns.last().expect("checked non-empty");
        let mut files = std::collections::BTreeSet::new();
        for turn in &turns {
            for info in &turn.changed_files {
                files.insert(info.path.clone());
            }
        }
        out.push(CodeRunSummary {
            goal: first.goal.clone(),
            turns: turns.len(),
            tool_calls: turns.iter().map(|t| t.tools.len()).sum(),
            changed_files: files.len(),
            input_tokens: turns.iter().map(|t| t.input_tokens).sum(),
            output_tokens: turns.iter().map(|t| t.output_tokens).sum(),
            elapsed_ms: turns.iter().map(|t| t.elapsed_ms).sum(),
            stop_reason: last.stop_reason.clone(),
            error: last.error.clone(),
            run_id,
            updated_at,
        });
    }
    Ok(out)
}

/// `code_get_run`: one persisted run by id for `workspace_root` (the active
/// workspace when None) — the session browser's detail view. A missing id or
/// an id from ANOTHER workspace reads as None (the same no-bleed rule as run
/// continuation: history never crosses roots).
pub async fn get_run(
    user_id: &str,
    run_id: &str,
    workspace_root: Option<String>,
) -> Result<Option<CodeRunSnapshot>, String> {
    let root = resolve_run_root(user_id, workspace_root).await?;
    let conn = kawai_db::db_connection(user_id)
        .await
        .map_err(|e| format!("open local db: {e}"))?;
    let mut rows = conn
        .query(
            "SELECT id, workspace_root, turns FROM code_runs WHERE id = ? AND workspace_root = ?",
            libsql::params![run_id, root.as_str()],
        )
        .await
        .map_err(|e| format!("read run: {e}"))?;
    let Some(row) = rows.next().await.map_err(|e| format!("read run: {e}"))? else {
        return Ok(None);
    };
    let run_id: String = row.get(0).map_err(|e| format!("read run: {e}"))?;
    let workspace_root: String = row.get(1).map_err(|e| format!("read run: {e}"))?;
    let turns_json: String = row.get(2).map_err(|e| format!("read run: {e}"))?;
    decode_snapshot(&conn, run_id, workspace_root, turns_json)
        .await
        .map(Some)
}

/// The journaled idle recap for one `(run_id, turn_count)` pair, if any.
async fn load_recap(
    conn: &libsql::Connection,
    run_id: &str,
    turn_count: i64,
) -> Result<Option<String>, String> {
    let mut rows = conn
        .query(
            "SELECT recap FROM code_recaps WHERE run_id = ? AND turn_count = ?",
            libsql::params![run_id, turn_count],
        )
        .await
        .map_err(|e| format!("read recap: {e}"))?;
    let Some(row) = rows.next().await.map_err(|e| format!("read recap: {e}"))? else {
        return Ok(None);
    };
    let recap: String = row.get(0).map_err(|e| format!("read recap: {e}"))?;
    Ok((!recap.trim().is_empty()).then_some(recap))
}

/// System prompt for the idle recap — omp's `recap-user.md` contract: under
/// 40 words, 1–2 plain sentences, no markdown; goal + current task, then one
/// next action.
const RECAP_SYSTEM: &str = "\
You write a terse recap for a user returning to a coding session. Reply with \
ONLY the recap: under 40 words, 1–2 plain sentences, no markdown. Lead with the \
overall goal and current task; then name one next action. Skip root-cause \
narrative, fix internals, secondary to-dos and tangents.";

/// Tauri-only op `code_recap`: generate the idle recap of the newest
/// persisted turn for a workspace (the active one when `workspace_root` is
/// None), journal it per (run_id, turn count) and return it. `Ok(None)` when
/// there is no run to recap. The caller's idle timer decides WHEN to ask —
/// this op only generates and journals.
pub async fn recap(user_id: &str, workspace_root: Option<String>) -> Result<Option<String>, String> {
    let root = resolve_run_root(user_id, workspace_root).await?;
    let conn = kawai_db::db_connection(user_id)
        .await
        .map_err(|e| format!("open local db: {e}"))?;
    let mut rows = conn
        .query(
            "SELECT id, turns FROM code_runs \
             WHERE workspace_root = ? ORDER BY updated_at DESC LIMIT 1",
            libsql::params![root.as_str()],
        )
        .await
        .map_err(|e| format!("read run: {e}"))?;
    let Some(row) = rows.next().await.map_err(|e| format!("read run: {e}"))? else {
        return Ok(None);
    };
    let run_id: String = row.get(0).map_err(|e| format!("read run: {e}"))?;
    let turns_json: String = row.get(1).map_err(|e| format!("read run: {e}"))?;
    let turns: Vec<CodeRunTurn> =
        serde_json::from_str(&turns_json).map_err(|e| format!("decode run: {e}"))?;
    let Some(turn) = turns.last() else {
        return Ok(None);
    };
    let turn_count = turns.len() as i64;
    if let Some(existing) = load_recap(&conn, &run_id, turn_count).await? {
        return Ok(Some(existing));
    }
    let mut task = format!("<recap>\nOverall goal: {}\n", cap_text(&turn.goal, 400));
    if let Some(answer) = &turn.answer {
        task.push_str(&format!("Current task result: {}\n", cap_text(answer, 500)));
    }
    if let Some(error) = &turn.error {
        task.push_str(&format!("Blocked by: {}\n", cap_text(error, 300)));
    }
    if !turn.changed_files.is_empty() {
        let paths: Vec<&str> = turn.changed_files.iter().map(|f| f.path.as_str()).collect();
        task.push_str(&format!("Files changed: {}\n", paths.join(", ")));
    }
    task.push_str("</recap>");
    let text = remote_llm::reason::reason_in_recovered(
        RECAP_SYSTEM,
        &task,
        "code-recap",
        None,
        Some(user_id.to_string()),
    )
    .await
    .map_err(|e| e.to_string())?;
    let recap = cap_text(kawai_agent::strip_markers(&text).trim(), 400);
    if recap.trim().is_empty() {
        return Ok(None);
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    // One recap per run is live: the newest turn count wins, older rows for
    // the same run are stale by construction.
    conn.execute(
        "DELETE FROM code_recaps WHERE run_id = ? AND turn_count < ?",
        libsql::params![run_id.as_str(), turn_count],
    )
    .await
    .map_err(|e| format!("save recap: {e}"))?;
    conn.execute(
        "INSERT INTO code_recaps (run_id, turn_count, recap, created_at) VALUES (?, ?, ?, ?) \
         ON CONFLICT(run_id, turn_count) DO UPDATE SET recap = excluded.recap, \
         created_at = excluded.created_at",
        libsql::params![run_id, turn_count, recap.as_str(), now],
    )
    .await
    .map_err(|e| format!("save recap: {e}"))?;
    Ok(Some(recap))
}

/// Stream one coding run: resolve the active workspace at this edge, build
/// the coder toolset, and drive the loop. `max_rounds` overrides the tier's
/// default cap; `run_id` continues the persisted turns of that run (fresh id
/// when omitted). `token` is `cancel_stream`'s knob — the stream is dropped
/// on cancel and the loop task aborts with it.
pub fn run_stream(
    user_id: &str,
    goal: String,
    max_rounds: Option<usize>,
    run_id: Option<String>,
    mode: Option<String>,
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
                run_stream_inner(&user_id, &goal, max_rounds, run_id, mode, &token, &tx).await;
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
    run_id: Option<String>,
    mode: Option<String>,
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
    let remote = remote_llm::RemoteLlm::from_env().is_some();
    let mut limits = LoopLimits::for_tier(remote);
    if let Some(cap) = max_rounds {
        limits.max_rounds = cap.clamp(1, 64);
    }
    // Session continuity: an explicit run id continues THIS workspace's
    // persisted turns; anything else starts a fresh chain.
    let run_id = run_id.filter(|id| !id.trim().is_empty());
    let active_run_id = match &run_id {
        Some(id) => id.clone(),
        None => new_run_id(),
    };
    let mut history: Vec<CodeRunTurn> = Vec::new();
    if let Some(id) = &run_id {
        match load_run_turns(user_id, id, &root).await {
            Ok(turns) => history = turns,
            Err(message) => {
                tracing::warn!(component = "code_run", error = %message, "run history unavailable")
            }
        }
    }
    let history_text = render_history(&history, limits.history_chars);
    let context_budget = super::code_context::ContextBudget::for_tier(remote);
    let model = Arc::new(RemoteCodeModel::new(user_id, None));
    let vibe = mode.as_deref() == Some("vibe");
    // Ids of checkpoints the agent explicitly creates DURING this run — the
    // run-scoped allow-list for the `code_rewind` tool.
    let run_checkpoints = crate::logic::code_checkpoint_tools::RunCheckpoints::new();
    // Vibe mode (`/vibe` adaptation): read-only director + persistent workers
    // on the real workspace. The director never edits or runs commands itself.
    let mut toolset = if vibe {
        let vibe_scope = super::code_vibe::scope_key(user_id, Path::new(&root));
        super::code_vibe::hydrate_scope(user_id, &vibe_scope).await;
        super::code_vibe::build_director_toolset(Arc::new(super::code_vibe::VibeContext {
            model: model.clone() as Arc<dyn CodeModel>,
            workspace: workspace.clone(),
            root: PathBuf::from(&root),
            limits,
            context: context_budget,
            token: token.clone(),
            scope_key: vibe_scope,
            user_id: user_id.to_string(),
            persist: true,
            tx: Some(tx.clone()),
        }))
    } else {
        code_tools::code_toolset(workspace)
    };
    // The direct coder can research docs/errors on the web and ask the user
    // clarifying questions; the Vibe director gets the read-only research
    // pair inside its own toolset builder (workers never block on the user).
    if !vibe {
        toolset = with_web_tools(toolset, user_id);
        toolset = with_memory_tools(toolset, user_id);
        toolset.add_tool(crate::logic::code_ask::CodeAskTool::new(tx.clone()));
        toolset.add_tool(crate::logic::code_checkpoint_tools::CodeCheckpointTool::new(
            std::path::PathBuf::from(&root),
            run_checkpoints.clone(),
        ));
        toolset.add_tool(crate::logic::code_checkpoint_tools::CodeRewindTool::new(
            std::path::PathBuf::from(&root),
            run_checkpoints.clone(),
        ));
        #[cfg(feature = "codegraph")]
        {
            toolset = with_codegraph(toolset, &root);
        }
    }
    let system = if vibe {
        super::code_vibe::director_system(Path::new(&root), toolset.get_tool_definitions(), context_budget)
    } else {
        render_system(Path::new(&root), toolset.get_tool_definitions(), context_budget)
    };
    let _ = tx.send(CodeRunEvent::Started {
        goal: goal.clone(),
        max_rounds: limits.max_rounds,
        tier: if vibe {
            "vibe".to_string()
        } else if remote {
            "cloud".to_string()
        } else {
            "device".to_string()
        },
    });
    // The child run: same model, same tools, an isolated clone per call. Its
    // limits are a slice of the parent's, so a delegated task can never
    // outlive the run that asked for it. Vibe workers already carry the full
    // toolset, so the director registers no nested subagent.
    if !vibe {
        let mut subagent_limits = limits;
        subagent_limits.max_rounds = subagent_limits.max_rounds.min(SUBAGENT_MAX_ROUNDS);
        subagent_limits.budget = subagent_limits.budget.min(SUBAGENT_BUDGET);
        toolset.add_tool(crate::logic::code_subagent::SubagentTool::new(
            Arc::clone(&model),
            PathBuf::from(&root),
            kawai_paths::user_data_dir(user_id).join("code-isolation"),
            subagent_limits,
            context_budget,
            user_id.to_string(),
        ));
    }
    let started = Instant::now();
    let mut outcome = run_loop(
        &*model,
        &toolset,
        &system,
        &history_text,
        &goal,
        limits,
        token,
        tx,
    )
    .await;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    // Persist the turn — finish AND model-error runs are part of the
    // session's history. A cancelled run saves nothing: the stream was
    // dropped, the turn is half of what the user saw.
    if outcome.stop_reason != "cancelled" && !token.is_cancelled() {
        let changed = std::mem::take(&mut outcome.changed);
        history.push(CodeRunTurn {
            goal: goal.clone(),
            answer: outcome.answer.clone(),
            error: outcome.error.clone(),
            stop_reason: outcome.stop_reason.to_string(),
            rounds: outcome.rounds,
            tools: outcome.tools,
            changed_files: changed,
            thinking: outcome.thinking,
            input_tokens: outcome.input_tokens,
            output_tokens: outcome.output_tokens,
            elapsed_ms,
        });
        if let Err(message) = save_run_turns(user_id, &active_run_id, &root, &history).await {
            tracing::warn!(component = "code_run", error = %message, "run history not saved");
        }
        // Durable per-turn rollback point: a snapshot commit on kawai's own
        // ref — the user's branches/index/worktree untouched. Best-effort by
        // contract: a checkpoint problem is a warning, never a failed run.
        let changed_this_turn = history.last().is_some_and(|t| !t.changed_files.is_empty());
        if changed_this_turn {
            if let Err(message) =
                crate::logic::code_git::checkpoint_after_turn(Path::new(&root), &goal).await
            {
                tracing::warn!(component = "code_run", error = %message, "git checkpoint skipped");
            }
        }
    }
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
                run_id = %active_run_id,
                stop_reason = outcome.stop_reason,
                rounds = outcome.rounds,
                tool_calls = outcome.tool_calls,
                files = outcome.files.len(),
                answer_chars = outcome.answer.as_ref().map(|a| a.chars().count()).unwrap_or(0),
                elapsed_ms,
                input_tokens = outcome.input_tokens,
                output_tokens = outcome.output_tokens,
                "run finished"
            );
            let _ = tx.send(CodeRunEvent::Finished {
                stop_reason: outcome.stop_reason.to_string(),
                rounds: outcome.rounds,
                tool_calls: outcome.tool_calls,
                files: outcome.files,
                elapsed_ms,
                input_tokens: outcome.input_tokens,
                output_tokens: outcome.output_tokens,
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
            _on_delta: Option<&'a (dyn Fn(&str) + Send + Sync)>,
            _on_thinking: Option<&'a (dyn Fn(&str) + Send + Sync)>,
        ) -> Pin<Box<dyn Future<Output = Result<ModelReply, String>> + Send + 'a>> {
            self.tasks.lock().unwrap().push(task.to_string());
            let reply = self.replies.lock().unwrap().pop_front().unwrap_or_else(|| {
                Err("script exhausted: the loop asked for more rounds than scripted".to_string())
            });
            Box::pin(async move { reply.map(ModelReply::from) })
        }
    }

    /// Streaming scripted model: pushes each scripted delta through the
    /// round's callback before returning the final reply — mirrors what the
    /// production seam does with real provider tokens.
    struct StreamingScriptedModel {
        turns: Mutex<VecDeque<(Vec<String>, Result<String, String>)>>,
    }

    impl StreamingScriptedModel {
        fn new(turns: Vec<(Vec<String>, Result<String, String>)>) -> Self {
            Self {
                turns: Mutex::new(turns.into()),
            }
        }
    }

    impl CodeModel for StreamingScriptedModel {
        fn complete<'a>(
            &'a self,
            _system: &'a str,
            _task: &'a str,
            on_delta: Option<&'a (dyn Fn(&str) + Send + Sync)>,
            _on_thinking: Option<&'a (dyn Fn(&str) + Send + Sync)>,
        ) -> Pin<Box<dyn Future<Output = Result<ModelReply, String>> + Send + 'a>> {
            let (deltas, reply) = self
                .turns
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| (Vec::new(), Err("script exhausted".to_string())));
            Box::pin(async move {
                if let Some(cb) = on_delta {
                    for delta in &deltas {
                        cb(delta);
                    }
                }
                reply.map(ModelReply::from)
            })
        }
    }

    /// Thinking scripted model: pushes each scripted reasoning tail through
    /// the round's thinking callback, then streams the prose deltas and
    /// returns the reply. Each reasoning entry is the FULL retained tail —
    /// replace semantics, mirroring `reason_in_impl`'s throttled preview.
    struct ThinkingScriptedModel {
        turns: Mutex<VecDeque<(Vec<String>, Vec<String>, Result<String, String>)>>,
    }

    impl ThinkingScriptedModel {
        fn new(turns: Vec<(Vec<String>, Vec<String>, Result<String, String>)>) -> Self {
            Self {
                turns: Mutex::new(turns.into()),
            }
        }
    }

    impl CodeModel for ThinkingScriptedModel {
        fn complete<'a>(
            &'a self,
            _system: &'a str,
            _task: &'a str,
            on_delta: Option<&'a (dyn Fn(&str) + Send + Sync)>,
            on_thinking: Option<&'a (dyn Fn(&str) + Send + Sync)>,
        ) -> Pin<Box<dyn Future<Output = Result<ModelReply, String>> + Send + 'a>> {
            let (thinking, deltas, reply) = self
                .turns
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| (Vec::new(), Vec::new(), Err("script exhausted".to_string())));
            Box::pin(async move {
                if let Some(cb) = on_thinking {
                    for chunk in &thinking {
                        cb(chunk);
                    }
                }
                if let Some(cb) = on_delta {
                    for delta in &deltas {
                        cb(delta);
                    }
                }
                reply.map(ModelReply::from)
            })
        }
    }

    /// Usage-carrying scripted model: each reply is `(text, input, output)`
    /// so the loop's per-turn tally can be pinned.
    struct UsageScriptedModel {
        replies: Mutex<VecDeque<Result<(String, u64, u64), String>>>,
    }

    impl UsageScriptedModel {
        fn new(replies: Vec<Result<(String, u64, u64), String>>) -> Self {
            Self {
                replies: Mutex::new(replies.into()),
            }
        }
    }

    impl CodeModel for UsageScriptedModel {
        fn complete<'a>(
            &'a self,
            _system: &'a str,
            _task: &'a str,
            _on_delta: Option<&'a (dyn Fn(&str) + Send + Sync)>,
            _on_thinking: Option<&'a (dyn Fn(&str) + Send + Sync)>,
        ) -> Pin<Box<dyn Future<Output = Result<ModelReply, String>> + Send + 'a>> {
            let reply = self
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Err("script exhausted".to_string()));
            Box::pin(async move {
                reply.map(|(text, input_tokens, output_tokens)| ModelReply {
                    text,
                    usage: remote_llm::RemoteUsage {
                        input_tokens,
                        output_tokens,
                    },
                })
            })
        }
    }

    #[test]
    fn scan_fences_finds_completed_spans_and_resumes() {
        let full = "```tool\n{\"tool\":\"code_write\",\"path\":\"a.rs\",\"content\":\"x\"}\n```\nafter\n```tool\n{\"tool\":\"code_read\",\"path\":\"b.rs\"}\n```";
        let (scan, inside, bodies) = scan_fences(full, 0, false);
        assert!(!inside);
        assert_eq!(bodies.len(), 2, "{bodies:?}");
        // One pass consumes BOTH fences — the resume point sits past the
        // last closer.
        assert_eq!(scan, full.len());

        // Resuming at the returned offset finds nothing new.
        let (_, inside, again) = scan_fences(full, scan, inside);
        assert!(!inside);
        assert!(again.is_empty());

        // An unterminated trailing fence is not reported, but the resume
        // point carries the in-fence flag — completion across deltas is
        // caught then (the same offset, now inside).
        let growing = "```tool\n{\"tool\":\"code_edit\"";
        let (scan, inside, bodies) = scan_fences(growing, 0, false);
        assert!(bodies.is_empty());
        assert!(inside);
        // The closure accumulates ONE buffer and resumes scan+inside into
        // it — the closer completing across deltas is found that way.
        let mut buf = growing.to_string();
        buf.push_str("}\n```");
        let (next, inside, bodies) = scan_fences(&buf, scan, inside);
        assert_eq!(bodies.len(), 1);
        assert!(!inside);
        assert_eq!(next, buf.len());
    }

    #[test]
    fn scan_fences_is_opener_insensitive_and_skips_prose_fences() {
        let mixed = "```TOOL\n{\"tool\":\"code_read\",\"path\":\"a\"}\n```\n```rust\nfn x() {}\n```\nplain ``` not a call";
        let (_, inside, bodies) = scan_fences(mixed, 0, false);
        assert!(!inside);
        assert_eq!(bodies.len(), 1, "{bodies:?}");
    }

    #[test]
    fn preview_call_tolerates_info_string_and_rejects_garbage() {
        let (tool, args) = preview_call("json\n{\"tool\":\"code_edit\",\"path\":\"a.rs\"}").expect("info string");
        assert_eq!(tool, "code_edit");
        assert_eq!(serde_json::from_str::<serde_json::Value>(&args).unwrap()["path"], "a.rs");
        assert!(preview_call("{\"tool\":\"code_edit\"").is_none(), "unterminated JSON");
        assert!(preview_call("{\"path\":\"a.rs\"}").is_none(), "no tool name");
        assert!(preview_call("a bare name").is_none());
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
            "",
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
        // Each round reports the context metering (cumulative usage + the
        // rendered task size against the tier budget).
        assert!(events.iter().any(|e| matches!(
            e,
            CodeRunEvent::Usage { context_chars, max_context_chars, .. }
                if *context_chars > 0 && *max_context_chars == limits().transcript_chars
        )));
    }

    #[tokio::test]
    async fn token_usage_tallies_across_rounds_into_the_outcome() {
        let (_dir, toolset) = workspace();
        let model = UsageScriptedModel::new(vec![
            Ok((fence("code_glob", serde_json::json!({ "pattern": "*.txt" })), 120, 30)),
            Ok(("Found hello.txt.".into(), 200, 40)),
        ]);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = run_loop(
            &model,
            &toolset,
            "system",
            "",
            "find the file",
            limits(),
            &CancellationToken::new(),
            &tx,
        )
        .await;
        assert_eq!(outcome.stop_reason, "answered");
        assert_eq!(outcome.rounds, 2);
        // Both the tool-call round and the answering round are tallied.
        assert_eq!(outcome.input_tokens, 320);
        assert_eq!(outcome.output_tokens, 70);
        let events = drain(&mut rx).await;
        // One Usage per round, cumulative: 120/30 then 320/70.
        let usage: Vec<(u64, u64)> = events
            .iter()
            .filter_map(|e| match e {
                CodeRunEvent::Usage {
                    input_tokens,
                    output_tokens,
                    ..
                } => Some((*input_tokens, *output_tokens)),
                _ => None,
            })
            .collect();
        assert_eq!(usage, vec![(120, 30), (320, 70)]);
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
            "",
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
            "",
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
            "",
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
            "",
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
            "",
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
            "",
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
        let outcome = run_loop(&model, &toolset, "system", "", "goal", limits(), &token, &tx).await;
        assert_eq!(outcome.stop_reason, "cancelled");
        assert_eq!(outcome.rounds, 0);
        assert!(model.tasks().is_empty());
    }

    #[test]
    fn render_task_elides_old_results_before_new_ones() {
        let step = |i: usize| StepRecord::Call {
            tool: "code_read".into(),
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
    fn changed_files_read_both_write_envelopes() {
        let edit = serde_json::json!({
            "kind": "code_edit",
            "files": [{ "path": "a.rs" }, { "path": "b/c.rs" }]
        });
        assert_eq!(
            changed_files(&edit.to_string()),
            vec![
                ChangedFileInfo { path: "a.rs".into(), created: false },
                ChangedFileInfo { path: "b/c.rs".into(), created: false },
            ]
        );
        let write = serde_json::json!({
            "kind": "code_write", "path": "new.ts",
            "stats": { "bytes": 4, "created": true }
        });
        assert_eq!(
            changed_files(&write.to_string()),
            vec![ChangedFileInfo { path: "new.ts".into(), created: true }]
        );
        let overwrite = serde_json::json!({
            "kind": "code_write", "path": "new.ts",
            "stats": { "bytes": 4, "created": false }
        });
        assert_eq!(
            changed_files(&overwrite.to_string()),
            vec![ChangedFileInfo { path: "new.ts".into(), created: false }]
        );
        let vibe = serde_json::json!({
            "kind": "code_vibe_spawn",
            "files": ["a.txt"],
            "changedFiles": [
                { "path": "a.txt", "created": true },
                { "path": "src/lib.rs", "created": false }
            ]
        });
        assert_eq!(
            changed_files(&vibe.to_string()),
            vec![
                ChangedFileInfo { path: "a.txt".into(), created: true },
                ChangedFileInfo { path: "src/lib.rs".into(), created: false },
            ]
        );
        assert!(changed_files("{\"kind\":\"code_read\"}").is_empty());
        assert!(changed_files("not json").is_empty());
    }

    #[test]
    fn render_system_carries_persona_workspace_protocol_and_tools() {
        let (_dir, toolset) = workspace();
        let system = render_system(
            Path::new("/tmp/project"),
            toolset.get_tool_definitions(),
            super::super::code_context::ContextBudget::for_tier(true),
        );
        assert!(system.contains("/tmp/project"));
        assert!(system.contains("```tool"));
        assert!(system.contains("<critical>"));
        assert!(system.contains("intent"));
        for name in [
            "code_read",
            "code_outline",
            "code_grep",
            "code_glob",
            "code_ast_grep",
            "code_ast_edit",
            "code_edit",
            "code_write",
            "code_todo",
        ] {
            assert!(system.contains(&format!("### {name}")), "missing {name}");
        }
    }

    #[test]
    fn web_tools_compose_only_when_an_engine_exists() {
        let set = ToolSet::default();
        let before = set.len();
        let set = with_web_tools(set, "test-user");
        if webread::any_engine() {
            assert_eq!(set.len(), before + 2);
            assert!(set.has_tool("web_read"));
            assert!(set.has_tool("web_search"));
        } else {
            assert_eq!(set.len(), before);
        }
    }

    #[test]
    fn render_system_injects_project_context_and_workspace_tree() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("AGENTS.md"), "Rule one: be terse.\n").unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), "pub fn x() {}\n").unwrap();
        std::fs::create_dir_all(dir.path().join("frontend")).unwrap();
        std::fs::write(dir.path().join("frontend/AGENTS.md"), "Frontend rule.\n").unwrap();
        let ws = code_tools::CodeWorkspace::new(dir.path().to_path_buf()).unwrap();
        let toolset = code_tools::code_toolset(ws);
        let system = render_system(
            dir.path(),
            toolset.get_tool_definitions(),
            super::super::code_context::ContextBudget::for_tier(true),
        );
        assert!(system.contains("<project-context>"), "system: {system}");
        assert!(system.contains("<file path=\"AGENTS.md\">"));
        assert!(system.contains("Rule one: be terse."));
        assert!(system.contains("<dir-context>"));
        assert!(system.contains("frontend/AGENTS.md"));
        assert!(system.contains("<workspace-tree>"));
        assert!(system.contains("src/"));
        assert!(system.contains("NEVER `grep`/`glob` for `AGENTS.md`"));
    }

    #[test]
    fn project_context_budget_is_tier_aware() {
        let dir = tempfile::tempdir().unwrap();
        let huge = "x".repeat(50_000);
        std::fs::write(dir.path().join("AGENTS.md"), &huge).unwrap();
        std::fs::write(dir.path().join("CLAUDE.md"), "second rule\n").unwrap();

        // Device tier: rule files stay bounded to the on-device KV window.
        let context = super::super::code_context::render_project_context(
            dir.path(),
            super::super::code_context::ContextBudget::for_tier(false),
        );
        assert!(context.contains("truncated:"), "context should note truncation");
        assert!(
            context.chars().count() < 20_000,
            "context must stay bounded, got {} chars",
            context.chars().count()
        );

        // Cloud tier: the rulebook rides in full (oh-my-pi parity) — no
        // truncation marker, the second file survives too.
        let context = super::super::code_context::render_project_context(
            dir.path(),
            super::super::code_context::ContextBudget::for_tier(true),
        );
        assert!(
            !context.contains("truncated:"),
            "cloud context must carry a 50k rulebook whole"
        );
        assert!(context.contains("second rule"), "second rule file must survive");
        assert!(context.contains(&huge), "cloud context must carry the full file");
    }

    #[tokio::test]
    async fn tool_intent_is_lifted_from_args_into_events_and_records() {
        let (_dir, toolset) = workspace();
        let model = ScriptedModel::new(vec![
            Ok(fence(
                "code_read",
                serde_json::json!({ "path": "hello.txt", "intent": "Reading greeting file" }),
            )),
            Ok("Done.".into()),
        ]);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = run_loop(
            &model,
            &toolset,
            "system",
            "",
            "read greeting",
            limits(),
            &CancellationToken::new(),
            &tx,
        )
        .await;
        assert_eq!(outcome.stop_reason, "answered");
        let events = drain(&mut rx).await;
        let (args, intent) = events
            .iter()
            .find_map(|e| match e {
                CodeRunEvent::ToolCall { tool, args, intent, .. } if tool == "code_read" => {
                    Some((args.clone(), intent.clone()))
                }
                _ => None,
            })
            .expect("toolCall event");
        assert_eq!(intent.as_deref(), Some("Reading greeting file"));
        assert!(!args.contains("intent"), "intent must be stripped from args: {args}");
        assert_eq!(outcome.tools.len(), 1);
        assert_eq!(outcome.tools[0].intent.as_deref(), Some("Reading greeting file"));
        assert!(!outcome.tools[0].args.contains("intent"));
        assert!(!model.tasks()[1].contains("intent"), "transcript carries clean args");
    }

    #[tokio::test]
    async fn read_only_batch_dispatches_all_calls_in_one_round() {
        let (_dir, toolset) = workspace();
        let model = ScriptedModel::new(vec![
            Ok(format!(
                "Two independent reads.\n{}\n{}\n",
                fence("code_glob", serde_json::json!({ "pattern": "*.txt" })),
                fence("code_read", serde_json::json!({ "path": "hello.txt" }))
            )),
            Ok("Both files are hello.txt.".into()),
        ]);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = run_loop(
            &model,
            &toolset,
            "system",
            "",
            "inspect the project",
            limits(),
            &CancellationToken::new(),
            &tx,
        )
        .await;
        assert_eq!(outcome.stop_reason, "answered");
        assert_eq!(outcome.rounds, 2);
        assert_eq!(outcome.tool_calls, 2);
        // Both calls dispatched from ONE round; the next round's task carries
        // BOTH results.
        let tasks = model.tasks();
        assert_eq!(tasks.len(), 2);
        assert!(tasks[1].contains("hello.txt"), "task: {}", tasks[1]);
        let events = drain(&mut rx).await;
        let tool_calls: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                CodeRunEvent::ToolCall { tool, .. } => Some(tool.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(tool_calls, vec!["code_glob", "code_read"]);
        let results: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                CodeRunEvent::ToolResult { tool, ok, .. } if *ok => Some(tool.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(results, vec!["code_glob", "code_read"]);
    }

    #[tokio::test]
    async fn thinking_streams_and_persists_on_the_turn() {
        let (_dir, toolset) = workspace();
        let model = ThinkingScriptedModel::new(vec![
            (
                // Round 1 reasons, then calls a tool.
                vec!["reading the task".into(), "reading the task carefully".into()],
                vec![],
                Ok(fence("code_glob", serde_json::json!({ "pattern": "*.txt" }))),
            ),
            (
                // Round 2 reasons again — its tail REPLACES round 1's.
                vec!["all clear now".into()],
                vec!["All done — found the files.".into()],
                Ok("All done — found the files.".into()),
            ),
        ]);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = run_loop(
            &model,
            &toolset,
            "system",
            "",
            "find text files",
            limits(),
            &CancellationToken::new(),
            &tx,
        )
        .await;
        let events = drain(&mut rx).await;
        let thinking: Vec<String> = events
            .iter()
            .filter_map(|e| match e {
                CodeRunEvent::Thinking { text } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(outcome.stop_reason, "answered");
        // Both rounds' previews streamed to the UI.
        assert!(thinking.contains(&"reading the task carefully".to_string()), "thinking: {thinking:?}");
        assert!(thinking.contains(&"all clear now".to_string()), "thinking: {thinking:?}");
        // The turn persists the LAST tail (replace semantics).
        assert_eq!(outcome.thinking.as_deref(), Some("all clear now"));
    }

    #[tokio::test]
    async fn a_batch_with_a_write_call_is_dispatched_in_order() {
        let (_dir, toolset) = workspace();
        let model = ScriptedModel::new(vec![
            Ok(format!(
                "{}\n{}\n",
                fence(
                    "code_write",
                    serde_json::json!({ "path": "new.txt", "content": "written\n" })
                ),
                fence("code_read", serde_json::json!({ "path": "new.txt" }))
            )),
            Ok("Wrote then read it back.".into()),
        ]);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = run_loop(
            &model,
            &toolset,
            "system",
            "",
            "write and verify",
            limits(),
            &CancellationToken::new(),
            &tx,
        )
        .await;
        assert_eq!(outcome.stop_reason, "answered");
        assert_eq!(outcome.tool_calls, 2);
        assert_eq!(outcome.changed.len(), 1);
        // The write is dispatched BEFORE the read: the read's result carries
        // the written content (order preserved, not concurrent).
        let tasks = model.tasks();
        assert!(tasks[1].contains("written"), "task: {}", tasks[1]);
        let events = drain(&mut rx).await;
        let writes = events.iter().filter_map(|e| match e {
            CodeRunEvent::ToolCall { tool, .. } if tool == "code_write" => Some(()),
            _ => None,
        });
        let write_seen = writes.count() == 1;
        assert!(write_seen);
    }

    #[tokio::test]
    async fn text_deltas_stream_until_the_tool_marker() {
        let (_dir, toolset) = workspace();
        let model = StreamingScriptedModel::new(vec![
            (
                vec![
                    "Let me look".into(),
                    " at the files.\n```".into(),
                    "tool\n{\"tool\": \"code_glob\", \"args\": {\"pattern\": \"*.txt\"}}\n```".into(),
                ],
                Ok(format!(
                    "```tool\n{}\n```",
                    serde_json::json!({ "tool": "code_glob", "args": { "pattern": "*.txt" } })
                )),
            ),
            (
                vec!["All done — found hello.txt in the project root.".into()],
                Ok("All done — found hello.txt.".into()),
            ),
        ]);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let _ = run_loop(
            &model,
            &toolset,
            "system",
            "",
            "find text files",
            limits(),
            &CancellationToken::new(),
            &tx,
        )
        .await;
        let events = drain(&mut rx).await;
        let streamed: String = events
            .iter()
            .filter_map(|e| match e {
                CodeRunEvent::TextDelta { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        // Prose before the marker reached the UI; the call's JSON never did.
        assert!(streamed.contains("Let me look"), "streamed: {streamed:?}");
        assert!(streamed.contains("at the files"), "streamed: {streamed:?}");
        assert!(!streamed.contains("code_glob"), "streamed: {streamed:?}");
        assert!(!streamed.contains("\"tool\""), "streamed: {streamed:?}");
        // The second round's prose streams too — the filter resets per round
        // (its held-back tail is covered by the final `answer` event).
        assert!(streamed.contains("All done"), "streamed: {streamed:?}");
    }

    #[tokio::test]
    async fn compaction_folds_old_steps_into_a_summary() {
        let (_dir, toolset) = workspace();
        let model = ScriptedModel::new(vec![
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.txt" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.rs" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.md" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.toml" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.json" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.lock" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.yml" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.yaml" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.sh" }))),
            Ok("### files matched: hello.txt; decisions: none pending".into()),
            Ok("All inspected.".into()),
        ]);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut l = limits();
        l.max_rounds = 12;
        l.result_chars = 60;
        l.transcript_chars = 400;
        let outcome = run_loop(
            &model,
            &toolset,
            "system",
            "",
            "inspect everything",
            l,
            &CancellationToken::new(),
            &tx,
        )
        .await;
        assert_eq!(outcome.stop_reason, "answered");
        assert_eq!(outcome.rounds, 10);
        let tasks = model.tasks();
        // The summarizer call's task carried the folded steps; the NEXT
        // round's task carries the summary instead of them.
        assert!(tasks[9].contains("Summarize these earlier coding steps"), "task: {}", tasks[9]);
        assert!(tasks[10].contains("summary of the steps above"), "task: {}", tasks[10]);
        assert!(tasks[10].contains("decisions: none pending"), "task: {}", tasks[10]);
        assert!(!tasks[10].contains("*.toml"), "folded step must be gone: {}", tasks[10]);
        assert!(tasks[10].contains("*.yaml"), "kept window survives: {}", tasks[10]);
        let events = drain(&mut rx).await;
        let compacted = events.iter().filter_map(|e| match e {
            CodeRunEvent::Compacted { summarized } => Some(*summarized),
            _ => None,
        }).collect::<Vec<_>>();
        assert_eq!(compacted, vec![5], "9 steps - 4 kept = 5 folded");
    }

    #[tokio::test]
    async fn compaction_failure_falls_back_to_elision() {
        let (_dir, toolset) = workspace();
        let model = ScriptedModel::new(vec![
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.txt" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.rs" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.md" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.toml" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.json" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.lock" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.yml" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.yaml" }))),
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.sh" }))),
            Err("no LLM available".into()),
            Ok("Answering anyway.".into()),
        ]);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut l = limits();
        l.max_rounds = 12;
        l.result_chars = 60;
        l.transcript_chars = 400;
        let outcome = run_loop(
            &model,
            &toolset,
            "system",
            "",
            "inspect everything",
            l,
            &CancellationToken::new(),
            &tx,
        )
        .await;
        assert_eq!(outcome.stop_reason, "answered");
        // The failed summarizer consumed the Err reply; the loop went on
        // with elision (old results elided, no Compacted event).
        let tasks = model.tasks();
        assert!(tasks[10].contains("result elided"), "task: {}", tasks[10]);
        let events = drain(&mut rx).await;
        assert!(!events
            .iter()
            .any(|e| matches!(e, CodeRunEvent::Compacted { .. })));
    }

    #[test]
    fn render_history_keeps_newest_turns_and_carries_the_essentials() {
        let turn = |goal: &str, answer: &str| CodeRunTurn {
            goal: goal.to_string(),
            answer: Some(answer.to_string()),
            error: None,
            stop_reason: "answered".to_string(),
            rounds: 3,
            tools: vec![CodeRunToolRecord {
                tool: "code_write".to_string(),
                args: "{}".to_string(),
                ok: true,
                elapsed_ms: 5,
                output: "{}".to_string(),
                intent: None,
            }],
            changed_files: vec![ChangedFileInfo { path: "src/a.ts".into(), created: true }],
            thinking: None,
            input_tokens: 0,
            output_tokens: 0,
            elapsed_ms: 0,
        };
        let turns: Vec<CodeRunTurn> = (0..40).map(|i| turn(&format!("goal {i}"), &format!("answer {i}"))).collect();
        let text = render_history(&turns, 1_000);
        assert!(text.starts_with("PREVIOUS TURNS"));
        // Newest kept, oldest dropped.
        assert!(text.contains("goal 39"));
        assert!(!text.contains("goal 0\n"));
        let files = render_history(
            &[turn("one goal", "one answer")],
            4_000,
        );
        assert!(files.contains("files changed: src/a.ts"));
        assert!(files.contains("result: one answer"));
        assert_eq!(render_history(&[], 4_000), "");
    }

    #[test]
    fn prose_filter_holds_back_split_markers_and_caps_the_stream() {
        // A marker split across deltas is still caught; the call JSON never
        // reaches the stream (a small tail stays held — the final `answer`
        // event carries the authoritative text).
        let mut f = ProseDeltaFilter::new();
        let mut streamed = String::new();
        for delta in ["Let me look at the files.\n```", "tool\n{\"tool\": \"code_glob\"", "\n```"] {
            if let Some(out) = f.push(delta) {
                streamed.push_str(&out);
            }
        }
        assert!(streamed.contains("Let me look at the files."), "streamed: {streamed:?}");
        assert!(!streamed.contains("code_glob"), "streamed: {streamed:?}");
        assert!(f.suppressed);
        assert_eq!(f.push("after the marker"), None);

        // A bare code fence in prose is NOT the marker and streams on.
        let mut f = ProseDeltaFilter::new();
        let mut streamed = String::new();
        if let Some(out) = f.push("see:\n```rust\nfn x() {}\n```\ndone") {
            streamed.push_str(&out);
        }
        assert!(streamed.contains("fn x() {}"), "streamed: {streamed:?}");
        assert!(!f.suppressed);

        // The stream cap stops forwarding without erroring.
        let mut f = ProseDeltaFilter::new();
        assert!(f.push(&"x".repeat(EVENT_OUTPUT_CHARS / 2)).is_some());
        assert!(f.push(&"x".repeat(EVENT_OUTPUT_CHARS)).is_none(), "over the cap");
        assert_eq!(f.push("more"), None);
    }

    #[derive(Debug)]
    struct EchoToolError;
    impl std::fmt::Display for EchoToolError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("echo failed")
        }
    }
    impl std::error::Error for EchoToolError {}

    macro_rules! stub_tool {
        ($name:ident, $const_name:literal, $output:literal) => {
            struct $name;
            impl kawai_tools::AgentTool for $name {
                const NAME: &'static str = $const_name;
                type Args = serde_json::Value;
                type Output = String;
                type Error = EchoToolError;
                fn description(&self) -> String {
                    Self::NAME.to_string()
                }
                fn parameters(&self) -> serde_json::Value {
                    serde_json::json!({ "type": "object" })
                }
                async fn call(&self, _args: Self::Args) -> Result<Self::Output, Self::Error> {
                    Ok($output.to_string())
                }
            }
        };
    }

    stub_tool!(
        StubVibeSpawn,
        "vibe_spawn",
        r#"{"kind":"code_vibe_spawn","ok":true,"changedFiles":[{"path":"a.txt","created":true}]}"#
    );
    stub_tool!(StubCodeRead, "code_read", r#"{"kind":"code_read","path":"a.txt"}"#);

    #[test]
    fn verified_paths_reads_path_and_paths() {
        assert_eq!(
            verified_paths("code_read", &serde_json::json!({ "path": "a.txt" })),
            vec!["a.txt".to_string()]
        );
        assert_eq!(
            verified_paths("code_grep", &serde_json::json!({ "paths": ["a.txt", "b.txt"] })),
            vec!["a.txt".to_string(), "b.txt".to_string()]
        );
        assert!(verified_paths("code_write", &serde_json::json!({ "path": "a.txt" })).is_empty());
    }

    #[tokio::test]
    async fn vibe_director_must_read_changed_files_before_answering() {
        let mut tools = ToolSet::new();
        tools.add_tool(StubVibeSpawn);
        tools.add_tool(StubCodeRead);
        let model = ScriptedModel::new(vec![
            Ok(fence("vibe_spawn", serde_json::json!({ "prompt": "create a.txt" }))),
            Ok("done, trust me".into()), // blocked: a.txt not read yet
            Ok(fence("code_read", serde_json::json!({ "path": "a.txt" }))),
            Ok("verified a.txt".into()),
        ]);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        drop(rx);
        let outcome = run_loop(&model, &tools, "system", "", "create and verify a.txt", limits(), &CancellationToken::new(), &tx).await;
        assert_eq!(outcome.stop_reason, "answered", "{outcome:?}");
        assert_eq!(outcome.rounds, 4, "one blocked answer + one read + final answer");
        assert_eq!(outcome.answer.as_deref(), Some("verified a.txt"));
    }

    /// The gate's teeth: a director that answers prose TWICE without reading
    /// gets its verification performed BY the loop (the `code_read`s dispatch
    /// through the same seam, clearing the pending set), so a dithering model
    /// settles with a verified answer instead of burning rounds to the cap.
    async fn gate_forces_the_read_when_the_director_dithers() {
        let mut tools = ToolSet::new();
        tools.add_tool(StubVibeSpawn);
        tools.add_tool(StubCodeRead);
        let model = ScriptedModel::new(vec![
            Ok(fence("vibe_spawn", serde_json::json!({ "prompt": "create a.txt" }))),
            Ok("done, trust me".into()),   // hold 1: guidance
            Ok("really, it's fine".into()), // hold 2: the loop reads a.txt itself
            Ok("verified a.txt".into()),   // model sees the contents and settles
        ]);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        drop(rx);
        let outcome = run_loop(&model, &tools, "system", "", "create and verify a.txt", limits(), &CancellationToken::new(), &tx).await;
        assert_eq!(outcome.stop_reason, "answered", "{outcome:?}");
        assert!(
            outcome.tools.iter().any(|t| t.tool == "code_read" && t.ok),
            "the forced verification read must land as a real tool record: {outcome:?}"
        );
        assert_eq!(outcome.answer.as_deref(), Some("verified a.txt"));
        assert!(
            outcome.rounds <= limits().max_rounds,
            "the forced path must not exceed the round budget"
        );
    }
}
