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
use super::code_run::{
	ChangedFileInfo, CodeModel, CodeRunEvent, LoopLimits, render_system, render_system_with_persona, run_loop,
};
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
	/// Set once the scope has been hydrated from `code_vibe_workers` (or the
	/// load was skipped), so a director turn never re-loads over live workers.
	hydrated: bool,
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

fn now_ms() -> i64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|d| d.as_millis() as i64)
		.unwrap_or(0)
}

/// Load the persisted worker rows for one scope. Best-effort: a DB error (or no
/// data dir) yields an empty roster, never a failed director turn.
async fn load_workers(user_id: &str, scope_key: &str) -> Vec<VibeWorker> {
	let Ok(conn) = kawai_db::db_connection(user_id).await else {
		return Vec::new();
	};
	let mut rows = match conn
		.query(
			"SELECT id, name, tier, state, turns, files, last_brief, answer, elapsed_ms, history \
			 FROM code_vibe_workers WHERE scope = ? ORDER BY created_at_ms ASC",
			libsql::params![scope_key],
		)
		.await
	{
		Ok(rows) => rows,
		Err(error) => {
			tracing::warn!(component = "code_vibe", error = %error, "worker roster not loaded");
			return Vec::new();
		}
	};
	let mut out = Vec::new();
	loop {
		match rows.next().await {
			Ok(Some(row)) => {
				let files_json: String = row.get(5).unwrap_or_else(|_| "[]".to_string());
				let files: Vec<String> = serde_json::from_str(&files_json).unwrap_or_default();
				let answer: Option<String> = row.get(7).unwrap_or(None);
				out.push(VibeWorker {
					id: row.get(0).unwrap_or_default(),
					name: row.get(1).unwrap_or_default(),
					tier: row.get(2).unwrap_or_default(),
					state: row.get(3).unwrap_or_else(|_| "parked".to_string()),
					turns: row.get::<i64>(4).unwrap_or(0).max(0) as usize,
					files,
					last_brief: row.get(6).unwrap_or_default(),
					answer,
					elapsed_ms: row.get::<i64>(8).unwrap_or(0).max(0) as u64,
					history: row.get(9).unwrap_or_default(),
				});
			}
			Ok(None) => break,
			Err(error) => {
				tracing::warn!(component = "code_vibe", error = %error, "worker roster truncated");
				break;
			}
		}
	}
	out
}

/// Upsert one worker row. Best-effort by contract — a persistence failure is a
/// warning, never a failed director turn.
async fn persist_worker(user_id: &str, scope_key: &str, worker: &VibeWorker) -> Result<(), String> {
	let conn = kawai_db::db_connection(user_id)
		.await
		.map_err(|e| format!("open local db: {e}"))?;
	let files = serde_json::to_string(&worker.files).map_err(|e| e.to_string())?;
	conn.execute(
		"INSERT INTO code_vibe_workers \
		 (scope, id, name, tier, state, turns, files, last_brief, answer, elapsed_ms, history, created_at_ms) \
		 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
		 ON CONFLICT(scope, id) DO UPDATE SET name = excluded.name, tier = excluded.tier, \
		 state = excluded.state, turns = excluded.turns, files = excluded.files, \
		 last_brief = excluded.last_brief, answer = excluded.answer, \
		 elapsed_ms = excluded.elapsed_ms, history = excluded.history",
		libsql::params![
			scope_key,
			worker.id.as_str(),
			worker.name.as_str(),
			worker.tier.as_str(),
			worker.state.as_str(),
			worker.turns as i64,
			files,
			worker.last_brief.as_str(),
			worker.answer.clone(),
			worker.elapsed_ms as i64,
			worker.history.as_str(),
			now_ms(),
		],
	)
	.await
	.map_err(|e| format!("save worker: {e}"))?;
	Ok(())
}

async fn delete_worker(user_id: &str, scope_key: &str, id: &str) -> Result<(), String> {
	let conn = kawai_db::db_connection(user_id)
		.await
		.map_err(|e| format!("open local db: {e}"))?;
	conn.execute(
		"DELETE FROM code_vibe_workers WHERE scope = ? AND id = ?",
		libsql::params![scope_key, id],
	)
	.await
	.map_err(|e| format!("delete worker: {e}"))?;
	Ok(())
}

/// Fold the persisted roster into the in-memory scope ONCE per scope, so a
/// restarted app's `vibe_list`/`vibe_send`/`vibe_kill` still recognise workers
/// spawned before the restart. Runs before the first tool call of a director
/// turn; the `hydrated` flag keeps a live scope from being reloaded over.
pub(crate) async fn hydrate_scope(user_id: &str, scope_key: &str) {
	let scope = scope_for(scope_key);
	if scope.lock().unwrap_or_else(|e| e.into_inner()).hydrated {
		return;
	}
	let persisted = load_workers(user_id, scope_key).await;
	let mut guard = scope.lock().unwrap_or_else(|e| e.into_inner());
	if guard.hydrated {
		return;
	}
	guard.hydrated = true;
	for worker in persisted {
		if let Some(n) = worker.id.strip_prefix('w').and_then(|n| n.parse::<usize>().ok()) {
			guard.next = guard.next.max(n);
		}
		if !guard.workers.iter().any(|w| w.id == worker.id) {
			guard.workers.push(worker);
		}
	}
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
	/// Identity the worker registry persists under (per-user DB). The director
	/// and its workers share it; the model never supplies it.
	pub user_id: String,
	/// Persist worker rows to `code_vibe_workers` so `vibe_list`/`vibe_send`
	/// survive an app restart. Off in unit tests (hermetic, no DB).
	pub persist: bool,
	/// Director event channel: worker progress is mapped to
	/// `CodeRunEvent::VibeProgress` (never raw worker events, which would
	/// corrupt the director's transcript).
	pub tx: Option<tokio::sync::mpsc::UnboundedSender<CodeRunEvent>>,
}

impl VibeContext {
	fn scope(&self) -> Arc<Mutex<VibeScope>> {
		scope_for(&self.scope_key)
	}

	/// Snapshot one worker from the in-memory scope and write it through to the
	/// DB. Best-effort: a persistence error is logged, never surfaced.
	async fn save_worker(&self, id: &str) {
		if !self.persist {
			return;
		}
		let worker = {
			let scope = self.scope();
			let guard = scope.lock().unwrap_or_else(|e| e.into_inner());
			guard.workers.iter().find(|w| w.id == id).cloned()
		};
		if let Some(worker) = worker {
			if let Err(error) = persist_worker(&self.user_id, &self.scope_key, &worker).await {
				tracing::warn!(component = "code_vibe", error = %error, "worker not persisted");
			}
		}
	}

	async fn drop_worker(&self, id: &str) {
		if !self.persist {
			return;
		}
		if let Err(error) = delete_worker(&self.user_id, &self.scope_key, id).await {
			tracing::warn!(component = "code_vibe", error = %error, "worker row not deleted");
		}
	}
}

/// One completed worker turn — the facts folded into the worker's registry row
/// and returned in the flat tool envelope.
struct WorkerRun {
	ok: bool,
	answer: String,
	files: Vec<String>,
	changed: Vec<ChangedFileInfo>,
	/// Files the worker read back successfully (`code_read`) during its turn —
	/// observable verification evidence for the director and the UI.
	verified_files: Vec<String>,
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
	let mut tools = crate::logic::code_run::with_web_tools(
		code_tools::code_toolset(ctx.workspace.clone()),
		&ctx.user_id,
	);
	#[cfg(feature = "codegraph")]
	{
		tools = crate::logic::code_run::with_codegraph(tools, &ctx.root.display().to_string());
	}
	let mut limits = ctx.limits;
	if tier == "fast" {
		limits.max_rounds = limits.max_rounds.min(FAST_MAX_ROUNDS);
		limits.budget = limits.budget.min(FAST_MAX_BUDGET);
	}
	let system = worker_system(&ctx.root, tools.get_tool_definitions(), ctx.context, tier, worker_id, name);
	let (worker_tx, mut worker_rx) = tokio::sync::mpsc::unbounded_channel::<CodeRunEvent>();
	let forward = ctx.tx.as_ref().map(|out| {
		let out = out.clone();
		let worker = worker_id.to_string();
		tokio::spawn(async move {
			while let Some(ev) = worker_rx.recv().await {
				let mapped = match ev {
					CodeRunEvent::TextDelta { text } => Some(("text", text)),
					CodeRunEvent::ToolCall { tool, intent, .. } => Some(("tool", intent.unwrap_or(tool))),
					CodeRunEvent::ToolPreview { tool, .. } => Some(("preview", tool)),
					CodeRunEvent::Thinking { text } => Some(("thinking", cap_chars(&text, 400))),
					_ => None,
				};
				if let Some((kind, text)) = mapped {
					if out
						.send(CodeRunEvent::VibeProgress {
							worker: worker.clone(),
							kind: kind.to_string(),
							text: cap_chars(&text, 1200),
						})
						.is_err()
					{
						break;
					}
				}
			}
		})
	});
	let outcome = run_loop(
		&*ctx.model,
		&tools,
		&system,
		history,
		brief,
		limits,
		&ctx.token,
		&worker_tx,
	)
	.await;
	drop(worker_tx);
	if let Some(handle) = forward {
		let _ = handle.await;
	}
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
	let mut verified_files = Vec::new();
	for record in &outcome.tools {
		if record.ok && record.tool == "code_read" {
			if let Ok(args) = serde_json::from_str::<Value>(&record.args) {
				if let Some(path) = args.get("path").and_then(|p| p.as_str()) {
					if !path.is_empty() && !verified_files.iter().any(|v| v == path) {
						verified_files.push(path.to_string());
					}
				}
			}
		}
	}
	WorkerRun {
		ok: outcome.error.is_none() && outcome.stop_reason != "cancelled",
		answer,
		files: outcome.files,
		changed: outcome.changed,
		verified_files,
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
	let persona = "## Role: Vibe director\n\
		 You DIRECT persistent worker sessions. You do NOT edit, write, run commands, or use any tool \
		 outside the manifest below — calls to `code_edit`, `code_write`, `code_ast_edit` or `code_shell` \
		 are NOT available to you and will fail. Delegate every implementation step by calling `vibe_spawn` \
		 with a self-contained brief (exact file paths, constraints, observable acceptance criteria), steer \
		 named workers with `vibe_send`, inspect them with `vibe_list`, stop them with `vibe_kill`. \
		 You can split independent workstreams across multiple workers.\n\
		 ## Verification contract (MANDATORY)\n\
		 After a worker settles, call `code_read` yourself on EVERY file in its `files` list before \
		 answering. Never rely on the worker's own report as proof. If the file is missing or wrong, \
		 steer the worker with `vibe_send` and read it again. End with a concise report naming each \
		 worker, the files it changed and what your own read confirmed.\n\n";
	render_system_with_persona(root, persona, definitions, budget)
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
	// Read-only research pair for the director (docs, error lookups).
	set = crate::logic::code_run::with_web_tools(set, &ctx.user_id);
	#[cfg(feature = "codegraph")]
	{
		set = crate::logic::code_run::with_codegraph(set, &ctx.root.display().to_string());
	}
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
	let scope_key = scope_key(user_id, &root);
	hydrate_scope(user_id, &scope_key).await;
	let toolset = build_director_toolset(Arc::new(VibeContext {
		model: model.clone() as Arc<dyn CodeModel>,
		workspace,
		root: root.clone(),
		limits,
		context,
		token: token.clone(),
		scope_key,
		user_id: user_id.to_string(),
		persist: true,
		tx: Some(tx.clone()),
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

/// `vibe_status`: the live worker roster for the ACTIVE workspace — the same
/// no-path rule as `code_revert`/`code_git_status`. Hydrates from
/// `code_vibe_workers` first, so a restarted app still shows the workers
/// spawned before the restart.
pub async fn status(user_id: &str) -> Result<Value, String> {
	let root = crate::logic::code::active_workspace_root(user_id)
		.await
		.ok_or_else(|| "no active workspace — pick a project folder in the Coding tab first".to_owned())?;
	let key = scope_key(user_id, Path::new(&root));
	hydrate_scope(user_id, &key).await;
	let scope = scope_for(&key);
	let guard = scope.lock().unwrap_or_else(|e| e.into_inner());
	Ok(json!({
		"kind": "code_vibe_status",
		"workers": guard.workers.iter().map(VibeWorker::info).collect::<Vec<_>>(),
		"note": NOTE,
	}))
}

/// omp's exit semantics: leaving vibe mode kills every remaining worker in
/// the ACTIVE workspace's scope — settled or mid-turn flag — and drops their
/// persisted rows, so entering the mode again starts fresh workers. A director
/// turn still in flight fails its later `vibe_send`/`vibe_wait` harmlessly
/// (the workers are gone); stopping that turn stays the user's Stop. Tauri-only
/// edge, the same deliberate two-wrappers break as [`status`].
pub async fn kill_all(user_id: &str) -> Result<Value, String> {
	let root = crate::logic::code::active_workspace_root(user_id)
		.await
		.ok_or_else(|| "no active workspace — pick a project folder in the Coding tab first".to_owned())?;
	let key = scope_key(user_id, Path::new(&root));
	let killed = kill_all_in_scope(user_id, &key, true).await;
	Ok(json!({
		"kind": "code_vibe_kill_all",
		"killed": killed,
		"note": NOTE,
	}))
}

/// The kill-all core over one scope key: clear the roster, drop the persisted
/// rows (`persist` off in tests — the writes are best-effort by contract).
/// Returns how many workers were killed.
pub(crate) async fn kill_all_in_scope(user_id: &str, key: &str, persist: bool) -> usize {
	hydrate_scope(user_id, key).await;
	let scope = scope_for(key);
	let ids: Vec<String> = {
		let mut guard = scope.lock().unwrap_or_else(|e| e.into_inner());
		let ids = guard.workers.iter().map(|w| w.id.clone()).collect::<Vec<_>>();
		guard.workers.clear();
		ids
	};
	if persist {
		for id in &ids {
			if let Err(error) = delete_worker(user_id, key, id).await {
				tracing::warn!(component = "code_vibe", error = %error, "worker row not deleted on kill_all");
			}
		}
	}
	ids.len()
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
		self.0.save_worker(&id).await;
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
			"verifiedFiles": run.verified_files,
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
		self.0.save_worker(&id).await;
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
			"verifiedFiles": run.verified_files,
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
		let (killed, removed_id) = {
			let scope = self.0.scope();
			let mut guard = scope.lock().unwrap_or_else(|e| e.into_inner());
			let removed_id = guard
				.workers
				.iter()
				.find(|w| w.id == args.session || w.name == args.session)
				.map(|w| w.id.clone());
			let before = guard.workers.len();
			guard.workers.retain(|w| w.id != args.session && w.name != args.session);
			(before > guard.workers.len(), removed_id)
		};
		if let Some(id) = &removed_id {
			self.0.drop_worker(id).await;
		}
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

	fn setup(
		replies: Vec<Result<String, String>>,
	) -> (
		tempfile::TempDir,
		Arc<VibeContext>,
		ToolSet,
		tokio::sync::mpsc::UnboundedReceiver<CodeRunEvent>,
	) {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path().join("project");
		std::fs::create_dir_all(&root).unwrap();
		std::fs::write(root.join("hello.txt"), "hello\n").unwrap();
		let mut limits = LoopLimits::for_tier(true);
		limits.max_rounds = 4;
		let workspace = CodeWorkspace::new(root.clone()).unwrap();
		let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
		let ctx = Arc::new(VibeContext {
			model: Arc::new(ScriptedModel { replies: Mutex::new(replies.into()) }),
			workspace,
			root: root.clone(),
			limits,
			context: ContextBudget::for_tier(true),
			token: CancellationToken::new(),
			scope_key: format!("test:{}:{}", std::process::id(), root.display()),
			user_id: String::new(),
			persist: false,
			tx: Some(tx),
		});
		let tools = build_director_toolset(Arc::clone(&ctx));
		(dir, ctx, tools, rx)
	}

	#[tokio::test]
	async fn director_is_read_only_and_spawns_a_persistent_worker() {
		let (_dir, _ctx, tools, _rx) = setup(vec![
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
		let (_dir, _ctx, tools, _rx) = setup(vec![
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
	async fn worker_steps_emit_vibe_progress_without_corrupting_director_events() {
		let (_dir, _ctx, tools, mut rx) = setup(vec![
			Ok(fence("vibe_spawn", json!({ "prompt": "write progress.txt" }))),
			Ok(fence("code_write", json!({ "path": "progress.txt", "content": "ok\n" }))),
			Ok("worker wrote progress.txt".into()),
			Ok("director done".into()),
		]);
		let spawn = tools
			.execute("vibe_spawn", json!({ "prompt": "write progress.txt" }).to_string())
			.await;
		assert!(spawn.is_success());
		let mut progress = Vec::new();
		while let Ok(ev) = rx.try_recv() {
			if let CodeRunEvent::VibeProgress { worker, kind, text } = ev {
				progress.push((worker, kind, text));
			}
		}
		assert!(
			progress.iter().any(|(_, kind, text)| kind == "tool" && text.contains("code_write")),
			"worker tool call did not stream as VibeProgress: {progress:?}"
		);
		assert!(progress.iter().any(|(worker, _, _)| worker == "w1"));
	}

	#[tokio::test]
	async fn sanitize_name_and_tier_alias() {
		let args: SpawnToolArgs = serde_json::from_value(json!({ "cli": "sonic", "name": "a/b-ok!", "prompt": "x" })).unwrap();
		assert_eq!(tier_of(args.tier.as_deref()), "fast");
		assert_eq!(sanitize_name(Some("a/b-ok!"), "w1"), "ab-ok");
		assert_eq!(sanitize_name(Some("///"), "w1"), "w1");
	}

	/// omp's exit contract: `/vibe` again kills EVERY worker in the scope —
	/// settled (`done`/`failed`) and mid-turn (`running`) alike. Filtering to
	/// settled-only here would resurrect running workers on the next entry.
	#[tokio::test]
	async fn kill_all_clears_every_worker_settled_or_running() {
		let key = format!(
			"test-user:{}",
			std::env::temp_dir().join(format!("vibe-kill-all-{}", std::process::id())).display()
		);
		let scope = scope_for(&key);
		{
			let mut guard = scope.lock().unwrap_or_else(|e| e.into_inner());
			guard.hydrated = true; // hermetic: the test never touches the DB
			for (id, state) in [("w1", "done"), ("w2", "running"), ("w3", "failed")] {
				guard.workers.push(VibeWorker {
					id: id.into(),
					name: format!("worker-{id}"),
					tier: "fast".into(),
					state: state.into(),
					turns: 1,
					files: vec![],
					last_brief: "brief".into(),
					answer: None,
					elapsed_ms: 5,
					history: String::new(),
				});
			}
		}
		let killed = kill_all_in_scope("test-user", &key, false).await;
		assert_eq!(killed, 3, "exit kills every worker, settled or mid-turn");
		let guard = scope.lock().unwrap_or_else(|e| e.into_inner());
		assert!(guard.workers.is_empty(), "the roster is empty after leaving the mode");
	}
}
