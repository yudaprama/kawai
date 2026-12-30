//! Vibe mode — the `/vibe` adaptation: a read-only DIRECTOR over persistent
//! worker sessions. The director verifies with the read-only code tools and
//! delegates all implementation to named workers (`fast` / `good` tiers) that
//! hold their own conversation history and run the full coding toolset on the
//! real workspace. Worker calls are serialized inside one director turn so two
//! workers cannot race on the same file; git checkpoints written per settled
//! turn remain the user's rollback surface.
//!
//! Envelopes are FLAT and `kind`-tagged, the repo-wide convention, so the
//! coding transcript's tool cards render them with dedicated views.

use std::{
	collections::HashMap,
	fmt,
	path::{Path, PathBuf},
	sync::{Arc, Mutex, OnceLock, RwLock},
	time::Duration,
};

use kawai_tools::{AgentTool, ToolDefinition, ToolSet};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::code_context::ContextBudget;
use super::code_run::{ChangedFileInfo, CodeModel, CodeRunEvent, LoopLimits, render_system, run_loop};
use code_tools::CodeWorkspace;

const MAX_WORKERS: usize = 4;
const WORKER_HISTORY_MAX: usize = 6000;
const FAST_MAX_ROUNDS: usize = 4;
const FAST_MAX_BUDGET: Duration = Duration::from_secs(180);
const NOTE: &str = "Mode Vibe: director hanya membaca dan memverifikasi; semua perubahan dilakukan worker.";

/// Process-global worker scopes, keyed by `<user_id>:<workspace root>`. Worker
/// state lives for the process lifetime so a director can steer the same worker
/// across rounds and across a continued `run_id` without respawning it.
fn scopes() -> &'static RwLock<HashMap<String, Arc<Mutex<VibeScope>>>> {
	static SCOPES: OnceLock<RwLock<HashMap<String, Arc<Mutex<VibeScope>>>>> = OnceLock::new();
	SCOPES.get_or_init(|| RwLock::new(HashMap::new()))
}

#[derive(Default)]
struct VibeScope {
	workers: Vec<VibeWorker>,
	next: usize,
}

#[derive(Clone)]
struct VibeWorker {
	id: String,
	name: String,
	tier: String,
	state: String,
	turns: usize,
	files: Vec<String>,
	last_brief: String,
	answer: Option<String>,
	elapsed_ms: u64,
	/// Rendered brief/answer history fed to the next `run_loop` call — this is
	/// what makes a worker a persistent conversation instead of a fresh task.
	history: String,
}

impl VibeWorker {
	fn info(&self) -> Value {
		json!({
			"id": self.id,
			"name": self.name,
			"tier": self.tier,
			"state": self.state,
			"turns": self.turns,
			"files": self.files,
			"lastBrief": self.last_brief,
			"answer": self.answer,
			"elapsedMs": self.elapsed_ms,
		})
	}
}

fn scope_for(key: &str) -> Arc<Mutex<VibeScope>> {
	if let Some(scope) = scopes().read().unwrap_or_else(|e| e.into_inner()).get(key) {
		return Arc::clone(scope);
	}
	let mut guard = scopes().write().unwrap_or_else(|e| e.into_inner());
	Arc::clone(guard.entry(key.to_string()).or_default())
}

fn sanitize_name(raw: Option<&str>, fallback: &str) -> String {
	let cleaned: String = raw
		.unwrap_or("")
		.chars()
		.filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
		.take(48)
		.collect();
	let trimmed = cleaned.trim_matches(|c| c == '-' || c == '_');
	if trimmed.is_empty() {
		fallback.to_string()
	} else {
		trimmed.to_string()
	}
}

fn tier_of(raw: Option<&str>) -> &'static str {
	match raw.map(str::to_ascii_lowercase).as_deref() {
		Some("fast") | Some("sonic") => "fast",
		_ => "good",
	}
}

fn cap_chars(text: &str, max: usize) -> String {
	if text.chars().count() <= max {
		return text.to_string();
	}
	let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
	out.push('…');
	out
}

/// Append one brief/answer exchange to a worker's carried history, bounded so
/// a long-lived worker never overflows the model's context window.
fn append_history(history: &mut String, brief: &str, result: &str) {
	let chunk = format!(
		"### brief\n{}\n### result\n{}\n\n",
		cap_chars(brief, 1500),
		cap_chars(result, 2500)
	);
	history.insert_str(0, &chunk);
	while history.chars().count() > WORKER_HISTORY_MAX {
		if let Some(pos) = history.rfind("\n\n") {
			history.truncate(pos);
		} else {
			history.clear();
			break;
		}
	}
}

/// Shared state every worker-control tool holds. `dyn CodeModel` keeps the
/// tool structs non-generic while preserving the `run_loop` seam (and its
/// scripted test model).
pub(crate) struct VibeContext {
	pub model: Arc<dyn CodeModel>,
	pub workspace: CodeWorkspace,
	pub root: PathBuf,
	pub limits: LoopLimits,
	pub context: ContextBudget,
	pub token: CancellationToken,
	pub scope_key: String,
}

impl VibeContext {
	fn scope(&self) -> Arc<Mutex<VibeScope>> {
		scope_for(&self.scope_key)
	}
}

/// One completed worker turn — the facts folded into the worker's registry row
/// and returned in the flat tool envelope.
struct WorkerRun {
	ok: bool,
	answer: String,
	files: Vec<String>,
	changed: Vec<ChangedFileInfo>,
	elapsed_ms: u64,
	rounds: usize,
}

async fn run_worker_turn(
	ctx: &VibeContext,
	worker_id: &str,
	name: &str,
	tier: &str,
	brief: &str,
	history: &str,
) -> WorkerRun {
	let started = std::time::Instant::now();
	let tools = code_tools::code_toolset(ctx.workspace.clone());
	let mut limits = ctx.limits;
	if tier == "fast" {
		limits.max_rounds = limits.max_rounds.min(FAST_MAX_ROUNDS);
		limits.budget = limits.budget.min(FAST_MAX_BUDGET);
	}
	let system = worker_system(&ctx.root, tools.get_tool_definitions(), ctx.context, tier, worker_id, name);
	let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<CodeRunEvent>();
	drop(rx);
	let outcome = run_loop(
		&*ctx.model,
		&tools,
		&system,
		history,
		brief,
		limits,
		&ctx.token,
		&tx,
	)
	.await;
	let answer = outcome
		.answer
		.clone()
		.or_else(|| outcome.error.clone())
		.unwrap_or_else(|| {
			if outcome.stop_reason == "cancelled" {
				"worker cancelled".to_string()
			} else {
				format!("worker stopped ({} rounds)", outcome.rounds)
			}
		});
	WorkerRun {
		ok: outcome.error.is_none() && outcome.stop_reason != "cancelled",
		answer,
		files: outcome.files,
		changed: outcome.changed,
		elapsed_ms: started.elapsed().as_millis() as u64,
		rounds: outcome.rounds,
	}
}

/// Director persona prepended to the shared `render_system` protocol: read and
/// verify only, delegate every edit to workers.
pub(crate) fn director_system(
	root: &Path,
	definitions: &[ToolDefinition],
	budget: ContextBudget,
) -> String {
	let mut out = String::from(
		"## Vibe director mode\n\
		 You DIRECT persistent worker sessions instead of editing or running commands yourself. \
		 You have ONLY read tools plus the `vibe_*` worker controls: split the goal into independent \
		 workstreams, call `vibe_spawn` with a self-contained brief (files, constraints, acceptance criteria), \
		 steer existing workers with `vibe_send`, inspect with `vibe_list`, stop with `vibe_kill`. \
		 After a worker settles, VERIFY its claims by reading the touched files with your read tools. \
		 Never claim a worker's work is correct without reading it. End with a concise report of \
		 what each worker did and what you verified.\n\n",
	);
	out.push_str(&render_system(root, definitions, budget));
	out
}

fn worker_system(
	root: &Path,
	definitions: &[ToolDefinition],
	budget: ContextBudget,
	tier: &str,
	worker_id: &str,
	name: &str,
) -> String {
	let mut out = format!(
		"## Vibe worker `{}` ({}) — id `{}`\n\
		 Complete the brief fully: edit files, run and verify your changes, and end with a \
		 concise report naming every file you changed and how you verified it. \
		 Do not spawn further subagents.\n\n",
		name, tier, worker_id
	);
	out.push_str(&render_system(root, definitions, budget));
	out
}

/// The director's tool manifest: read-only verification tools + five worker
/// controls. No `code_edit`/`code_write`/`code_shell` — those belong to workers.
pub(crate) fn build_director_toolset(ctx: Arc<VibeContext>) -> ToolSet {
	let mut set = code_tools::code_read_toolset(ctx.workspace.clone());
	set.add_tool(VibeSpawnTool(Arc::clone(&ctx)));
	set.add_tool(VibeSendTool(Arc::clone(&ctx)));
	set.add_tool(VibeWaitTool(Arc::clone(&ctx)));
	set.add_tool(VibeKillTool(Arc::clone(&ctx)));
	set.add_tool(VibeListTool(ctx));
	set
}

/// Format a scope key shared by the director run and its workers.
pub(crate) fn scope_key(user_id: &str, root: &Path) -> String {
	format!("{user_id}:{}", root.display())
}

/// Headless entry point for real-model verification (`code_vibe_smoke`): one
/// director turn over `root` with the exact toolset/persona `code_run` uses in
/// vibe mode, streaming the same [`CodeRunEvent`] union. No workspace picker,
/// SQLite or Tauri shell required.
pub fn run_director(
	user_id: &str,
	root: PathBuf,
	goal: String,
	max_rounds: Option<usize>,
	token: CancellationToken,
) -> impl futures_util::Stream<Item = CodeRunEvent> {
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
				run_director_inner(&user_id, root, goal, max_rounds, &token, &tx).await;
			})
		};
		drop(tx);
		let mut _abort = AbortOnDrop(worker);
		while let Some(event) = rx.recv().await {
			yield event;
		}
	}
}

async fn run_director_inner(
	user_id: &str,
	root: PathBuf,
	goal: String,
	max_rounds: Option<usize>,
	token: &CancellationToken,
	tx: &tokio::sync::mpsc::UnboundedSender<CodeRunEvent>,
) {
	let Ok(workspace) = code_tools::CodeWorkspace::shared(root.clone()) else {
		let _ = tx.send(CodeRunEvent::Error { message: "invalid workspace root".into() });
		return;
	};
	let remote = remote_llm::RemoteLlm::from_env().is_some();
	let mut limits = LoopLimits::for_tier(remote);
	if let Some(cap) = max_rounds {
		limits.max_rounds = cap.clamp(1, 64);
	}
	let context = ContextBudget::for_tier(remote);
	let model = Arc::new(super::code_run::RemoteCodeModel::new(user_id, None));
	let toolset = build_director_toolset(Arc::new(VibeContext {
		model: model.clone() as Arc<dyn CodeModel>,
		workspace,
		root: root.clone(),
		limits,
		context,
		token: token.clone(),
		scope_key: scope_key(user_id, &root),
	}));
	let system = director_system(&root, toolset.get_tool_definitions(), context);
	let _ = tx.send(CodeRunEvent::Started {
		goal: goal.clone(),
		max_rounds: limits.max_rounds,
		tier: "vibe".to_string(),
	});
	let started = std::time::Instant::now();
	let outcome = run_loop(&*model, &toolset, &system, "", &goal, limits, token, tx).await;
	match outcome.error {
		Some(message) => {
			let _ = tx.send(CodeRunEvent::Error { message });
		}
		None => {
			let _ = tx.send(CodeRunEvent::Finished {
				stop_reason: outcome.stop_reason.to_string(),
				rounds: outcome.rounds,
				tool_calls: outcome.tool_calls,
				files: outcome.files,
				elapsed_ms: started.elapsed().as_millis() as u64,
				input_tokens: outcome.input_tokens,
				output_tokens: outcome.output_tokens,
			});
		}
	}
}

#[derive(Debug)]
struct VibeError(String);

impl fmt::Display for VibeError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.0)
	}
}
impl std::error::Error for VibeError {}

/// `vibe_spawn` args: `{ tier: "fast" | "good", prompt, name? }`. Model-written
/// JSON uses `tier`; the alias keeps `cli` (omp's spelling) working too.
#[derive(Deserialize)]
struct SpawnToolArgs {
	#[serde(default, alias = "cli")]
	tier: Option<String>,
	prompt: String,
	name: Option<String>,
}

#[derive(Deserialize)]
struct SendArgs {
	session: String,
	message: String,
}

#[derive(Deserialize)]
struct WaitArgs {
	sessions: Option<Vec<String>>,
	#[serde(default, alias = "timeoutMs")]
	timeout_ms: Option<u64>,
}

#[derive(Deserialize)]
struct KillArgs {
	session: String,
}

#[derive(Deserialize)]
struct ListArgs {}

struct VibeSpawnTool(Arc<VibeContext>);

impl AgentTool for VibeSpawnTool {
	const NAME: &'static str = "vibe_spawn";
	type Args = SpawnToolArgs;
	type Output = String;
	type Error = VibeError;

	fn description(&self) -> String {
		"Start a persistent Vibe worker on the real workspace with a self-contained brief. \
		 `tier` is `fast` (mechanical execution, smaller budget) or `good` (design, review, harder work). \
		 The worker has the full coding toolset and keeps its conversation history for later `vibe_send` \
		 steering. Call `vibe_list` to see workers; verify touched files yourself with `code_read`. \
		 At most 4 live workers per scope."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"properties": {
				"tier": { "type": "string", "enum": ["fast", "good"], "description": "Worker tier: fast for mechanical work, good for judgment/refactors." },
				"prompt": { "type": "string", "description": "Self-contained first brief: files, constraints, observable acceptance criteria." },
				"name": { "type": "string", "description": "Optional short worker label (max 48 chars)." }
			},
			"required": ["prompt"],
			"additionalProperties": false
		})
	}

	async fn call(&self, args: Self::Args) -> Result<Self::Output, Self::Error> {
		let brief = args.prompt.trim().to_string();
		if brief.is_empty() {
			return Err(VibeError("prompt is required".to_string()));
		}
		let tier = tier_of(args.tier.as_deref());
		let scope = self.0.scope();
		let (id, name) = {
			let mut guard = scope.lock().unwrap_or_else(|e| e.into_inner());
			if guard.workers.len() >= MAX_WORKERS {
				return Err(VibeError(format!("worker cap reached ({MAX_WORKERS}); call vibe_kill first")));
			}
			guard.next += 1;
			let id = format!("w{}", guard.next);
			let name = sanitize_name(args.name.as_deref(), &id);
			(guard.workers.iter().any(|w| w.name == name))
				.then(|| Err(VibeError(format!("worker name {name:?} already exists"))))
				.unwrap_or(Ok(()))?;
			let worker = VibeWorker {
				id: id.clone(),
				name: name.clone(),
				tier: tier.to_string(),
				state: "running".to_string(),
				turns: 0,
				files: Vec::new(),
				last_brief: cap_chars(&brief, 300),
				answer: None,
				elapsed_ms: 0,
				history: String::new(),
			};
			guard.workers.push(worker);
			(id, name)
		};
		// Worker execution is OUTSIDE the lock: a slow model call never blocks
		// `vibe_list`/`vibe_kill` from another round.
		let run = run_worker_turn(&self.0, &id, &name, tier, &brief, "").await;
		{
			let mut guard = scope.lock().unwrap_or_else(|e| e.into_inner());
			if let Some(worker) = guard.workers.iter_mut().find(|w| w.id == id) {
				worker.state = if run.ok { "done" } else { "failed" }.to_string();
				worker.turns += 1;
				worker.files = run.files.clone();
				worker.answer = Some(cap_chars(&run.answer, 1200));
				worker.elapsed_ms = run.elapsed_ms;
				append_history(&mut worker.history, &brief, &run.answer);
			}
		}
		Ok(json!({
			"kind": "code_vibe_spawn",
			"id": id,
			"name": name,
			"tier": tier,
			"ok": run.ok,
			"state": if run.ok { "done" } else { "failed" },
			"answer": cap_chars(&run.answer, 1200),
			"files": run.files,
			"changedFiles": run.changed,
			"rounds": run.rounds,
			"elapsedMs": run.elapsed_ms,
			"note": NOTE,
		})
		.to_string())
	}
}

struct VibeSendTool(Arc<VibeContext>);

impl AgentTool for VibeSendTool {
	const NAME: &'static str = "vibe_send";
	type Args = SendArgs;
	type Output = String;
	type Error = VibeError;

	fn description(&self) -> String {
		"Steer an existing persistent Vibe worker with a follow-up message. The worker keeps \
		 its prior briefs, answers and isolated conversation context. Use `vibe_list` for ids."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"properties": {
				"session": { "type": "string", "description": "Worker id from vibe_spawn/vibe_list (e.g. w1)." },
				"message": { "type": "string", "description": "Correction or next step for this worker." }
			},
			"required": ["session", "message"],
			"additionalProperties": false
		})
	}

	async fn call(&self, args: Self::Args) -> Result<Self::Output, Self::Error> {
		let message = args.message.trim().to_string();
		if message.is_empty() {
			return Err(VibeError("message is required".to_string()));
		}
		let (id, name, tier, history) = {
			let guard = self.0.scope();
			let guard = guard.lock().unwrap_or_else(|e| e.into_inner());
			let worker = guard
				.workers
				.iter()
				.find(|w| w.id == args.session || w.name == args.session)
				.ok_or_else(|| VibeError(format!("unknown worker {:?}; call vibe_list", args.session)))?;
			(worker.id.clone(), worker.name.clone(), worker.tier.clone(), worker.history.clone())
		};
		let run = run_worker_turn(&self.0, &id, &name, &tier, &message, &history).await;
		{
			let guard = self.0.scope();
			let mut guard = guard.lock().unwrap_or_else(|e| e.into_inner());
			if let Some(worker) = guard.workers.iter_mut().find(|w| w.id == id) {
				worker.state = if run.ok { "done" } else { "failed" }.to_string();
				worker.turns += 1;
				worker.files = run.files.clone();
				worker.last_brief = cap_chars(&message, 300);
				worker.answer = Some(cap_chars(&run.answer, 1200));
				worker.elapsed_ms = run.elapsed_ms;
				append_history(&mut worker.history, &message, &run.answer);
			}
		}
		Ok(json!({
			"kind": "code_vibe_send",
			"id": id,
			"name": name,
			"tier": tier,
			"ok": run.ok,
			"state": if run.ok { "done" } else { "failed" },
			"answer": cap_chars(&run.answer, 1200),
			"files": run.files,
			"changedFiles": run.changed,
			"rounds": run.rounds,
			"elapsedMs": run.elapsed_ms,
			"note": NOTE,
		})
		.to_string())
	}
}

struct VibeWaitTool(Arc<VibeContext>);

impl AgentTool for VibeWaitTool {
	const NAME: &'static str = "vibe_wait";
	type Args = WaitArgs;
	type Output = String;
	type Error = VibeError;

	fn description(&self) -> String {
		"Report the settled state of workers (all, or the named `sessions`). Workers execute \
		 synchronously inside spawn/send in this runtime, so a call here returns the current \
		 roster with each worker's answer and changed files — use it after steering to collect \
		 results before verifying them."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"properties": {
				"sessions": { "type": "array", "items": { "type": "string" }, "description": "Optional worker ids to inspect." },
				"timeoutMs": { "type": "integer", "description": "Accepted for compatibility; workers settle before spawn/send returns." }
			},
			"additionalProperties": false
		})
	}

	async fn call(&self, args: Self::Args) -> Result<Self::Output, Self::Error> {
		let guard = self.0.scope();
		let guard = guard.lock().unwrap_or_else(|e| e.into_inner());
		let wanted: Vec<VibeWorker> = match &args.sessions {
			Some(ids) => guard
				.workers
				.iter()
				.filter(|w| ids.contains(&w.id) || ids.contains(&w.name))
				.cloned()
				.collect(),
			None => guard.workers.clone(),
		};
		Ok(json!({
			"kind": "code_vibe_wait",
			"workers": wanted.iter().map(VibeWorker::info).collect::<Vec<_>>(),
			"timeoutMs": args.timeout_ms,
			"note": NOTE,
		})
		.to_string())
	}
}

struct VibeKillTool(Arc<VibeContext>);

impl AgentTool for VibeKillTool {
	const NAME: &'static str = "vibe_kill";
	type Args = KillArgs;
	type Output = String;
	type Error = VibeError;

	fn description(&self) -> String {
		"Stop and remove a persistent Vibe worker (by id or name). Its changes in the workspace \
		 stay; use the Coding checkpoints/Undo rail to roll them back."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"properties": {
				"session": { "type": "string", "description": "Worker id or name from vibe_list." }
			},
			"required": ["session"],
			"additionalProperties": false
		})
	}

	async fn call(&self, args: Self::Args) -> Result<Self::Output, Self::Error> {
		let guard = self.0.scope();
		let mut guard = guard.lock().unwrap_or_else(|e| e.into_inner());
		let before = guard.workers.len();
		guard.workers.retain(|w| w.id != args.session && w.name != args.session);
		let killed = before > guard.workers.len();
		Ok(json!({
			"kind": "code_vibe_kill",
			"session": args.session,
			"killed": killed,
			"note": NOTE,
		})
		.to_string())
	}
}

struct VibeListTool(Arc<VibeContext>);

impl AgentTool for VibeListTool {
	const NAME: &'static str = "vibe_list";
	type Args = ListArgs;
	type Output = String;
	type Error = VibeError;

	fn description(&self) -> String {
		"List the live Vibe workers in spawn order with tier, state, turn count, changed files \
		 and last brief. Call this before `vibe_send` or `vibe_kill` to get worker ids."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({ "type": "object", "properties": {}, "additionalProperties": false })
	}

	async fn call(&self, _args: Self::Args) -> Result<Self::Output, Self::Error> {
		let guard = self.0.scope();
		let guard = guard.lock().unwrap_or_else(|e| e.into_inner());
		Ok(json!({
			"kind": "code_vibe_list",
			"workers": guard.workers.iter().map(VibeWorker::info).collect::<Vec<_>>(),
			"note": NOTE,
		})
		.to_string())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::collections::VecDeque;
	use std::future::Future;
	use std::pin::Pin;
	use std::sync::Mutex;

	use serde_json::json;

	#[derive(Default)]
	struct ScriptedModel {
		replies: Mutex<VecDeque<Result<String, String>>>,
	}

	impl CodeModel for ScriptedModel {
		fn complete<'a>(
			&'a self,
			_system: &'a str,
			_task: &'a str,
			_on_delta: Option<&'a (dyn Fn(&str) + Send + Sync)>,
			_on_thinking: Option<&'a (dyn Fn(&str) + Send + Sync)>,
		) -> Pin<Box<dyn Future<Output = Result<super::super::code_run::ModelReply, String>> + Send + 'a>> {
			let reply = self.replies.lock().unwrap().pop_front().unwrap_or(Ok("done".into()));
			Box::pin(async move { reply.map(super::super::code_run::ModelReply::from) })
		}
	}

	fn fence(tool: &str, args: Value) -> String {
		format!("```tool\n{}\n```", json!({ "tool": tool, "args": args }))
	}

	fn setup(replies: Vec<Result<String, String>>) -> (tempfile::TempDir, Arc<VibeContext>, ToolSet) {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path().join("project");
		std::fs::create_dir_all(&root).unwrap();
		std::fs::write(root.join("hello.txt"), "hello\n").unwrap();
		let mut limits = LoopLimits::for_tier(true);
		limits.max_rounds = 4;
		let workspace = CodeWorkspace::new(root.clone()).unwrap();
		let ctx = Arc::new(VibeContext {
			model: Arc::new(ScriptedModel { replies: Mutex::new(replies.into()) }),
			workspace,
			root: root.clone(),
			limits,
			context: ContextBudget::for_tier(true),
			token: CancellationToken::new(),
			scope_key: format!("test:{}:{}", std::process::id(), root.display()),
		});
		let tools = build_director_toolset(Arc::clone(&ctx));
		(dir, ctx, tools)
	}

	#[tokio::test]
	async fn director_is_read_only_and_spawns_a_persistent_worker() {
		let (_dir, _ctx, tools) = setup(vec![
			Ok(fence("vibe_spawn", json!({ "tier": "fast", "name": "builder", "prompt": "create a.txt" }))),
			Ok(fence("code_write", json!({ "path": "a.txt", "content": "from worker\n" }))),
			Ok("created a.txt".into()),
			Ok(fence("vibe_list", json!({}))),
			Ok("worker created a.txt; verified".into()),
		]);
		assert!(tools.has_tool("code_read"));
		assert!(tools.has_tool("vibe_spawn"));
		assert!(!tools.has_tool("code_write"), "director must not edit directly");
		assert!(!tools.has_tool("code_shell"), "director must not run commands directly");

		let spawn = tools.execute("vibe_spawn", json!({ "tier": "fast", "name": "builder", "prompt": "create a.txt" }).to_string()).await;
		let spawn: Value = serde_json::from_str(spawn.text().unwrap()).unwrap();
		assert_eq!(spawn["kind"], "code_vibe_spawn");
		assert_eq!(spawn["ok"], true, "{spawn}");
		assert_eq!(spawn["name"], "builder");
		let id = spawn["id"].as_str().unwrap().to_string();
		assert_eq!(spawn["files"][0], "a.txt");
		assert_eq!(spawn["changedFiles"][0]["path"], "a.txt");
		assert_eq!(spawn["changedFiles"][0]["created"], true);

		let list = tools.execute("vibe_list", "{}").await;
		let list: Value = serde_json::from_str(list.text().unwrap()).unwrap();
		assert_eq!(list["kind"], "code_vibe_list");
		assert_eq!(list["workers"].as_array().unwrap().len(), 1);
		assert_eq!(list["workers"][0]["id"], id);
		assert_eq!(list["workers"][0]["state"], "done");
	}

	#[tokio::test]
	async fn vibe_send_steers_the_same_worker_and_vibe_kill_removes_it() {
		let (_dir, _ctx, tools) = setup(vec![
			Ok(fence("vibe_spawn", json!({ "prompt": "first brief" }))),
			Ok("first done".into()),
			Ok(fence("vibe_send", json!({ "session": "w1", "message": "update b.txt" }))),
			Ok(fence("code_write", json!({ "path": "b.txt", "content": "second\n" }))),
			Ok("second done".into()),
			Ok(fence("vibe_kill", json!({ "session": "w1" }))),
			Ok("all done".into()),
		]);
		let spawn = tools.execute("vibe_spawn", json!({ "prompt": "first brief" }).to_string()).await;
		let spawn: Value = serde_json::from_str(spawn.text().unwrap()).unwrap();
		assert_eq!(spawn["id"], "w1");

		let send = tools.execute("vibe_send", json!({ "session": "w1", "message": "update b.txt" }).to_string()).await;
		let send: Value = serde_json::from_str(send.text().unwrap()).unwrap();
		assert_eq!(send["kind"], "code_vibe_send");
		assert_eq!(send["ok"], true, "{send}");

		let kill = tools.execute("vibe_kill", json!({ "session": "w1" }).to_string()).await;
		let kill: Value = serde_json::from_str(kill.text().unwrap()).unwrap();
		assert_eq!(kill["kind"], "code_vibe_kill");
		assert_eq!(kill["killed"], true);

		let list = tools.execute("vibe_list", "{}").await;
		let list: Value = serde_json::from_str(list.text().unwrap()).unwrap();
		assert_eq!(list["workers"].as_array().unwrap().len(), 0);
	}

	#[tokio::test]
	async fn sanitize_name_and_tier_alias() {
		let args: SpawnToolArgs = serde_json::from_value(json!({ "cli": "sonic", "name": "a/b-ok!", "prompt": "x" })).unwrap();
		assert_eq!(tier_of(args.tier.as_deref()), "fast");
		assert_eq!(sanitize_name(Some("a/b-ok!"), "w1"), "ab-ok");
		assert_eq!(sanitize_name(Some("///"), "w1"), "w1");
	}
}
