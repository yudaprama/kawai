//! `code_subagent` — the coding loop's isolated child run.
//!
//! The parent agent delegates one self-contained task; the child runs the SAME
//! open loop over the SAME code tools, but on a throwaway copy-on-write clone
//! of the workspace ([`code_tools::isolate`]). Nothing it writes reaches the
//! real project: the tool answers with the child's closing prose, the changed
//! files and a unified diff, and the parent decides whether to replay that
//! diff through the normal edit tools.
//!
//! The child's toolset deliberately carries no `code_subagent` of its own
//! (one level, no recursion), and its edit store is fresh
//! ([`CodeWorkspace::new`], never `shared`): the clone's undo history is
//! disposable and must not evict the real workspace's slot.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use code_tools::CodeWorkspace;
use kawai_tools::AgentTool;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::code_context::ContextBudget;
use super::code_run::{CodeModel, LoopLimits, ModelReply, render_system, run_loop};

/// Cap on the unified diff carried in the tool result. The loop caps the
/// result again when feeding it back; this keeps the envelope itself bounded.
const DIFF_MAX_CHARS: usize = 12_000;

/// Cap on the child's tool records echoed into the envelope.
const TOOL_RECORDS_MAX: usize = 32;

const NOTE: &str = "Subagent berjalan di salinan terisolasi; workspace asli tidak tersentuh. \
Diff di atas adalah usulan — terapkan lewat code_edit/code_write bila mau.";

/// The subagent tool: one isolated child loop per call.
pub struct SubagentTool<M: CodeModel> {
	model: Arc<M>,
	workspace_root: PathBuf,
	/// Base directory for the disposable clone; lives under the user's data
	/// dir (`code-isolation/`), swept on teardown.
	scratch: PathBuf,
	limits: LoopLimits,
	/// The parent run's context budget: the child sees the rulebook the same
	/// way its parent does.
	context: ContextBudget,
	/// Owner of the parent run — namespaces the child's web-search cache.
	user_id: String,
}

impl<M: CodeModel> SubagentTool<M> {
	pub fn new(
		model: Arc<M>,
		workspace_root: PathBuf,
		scratch: PathBuf,
		limits: LoopLimits,
		context: ContextBudget,
		user_id: String,
	) -> Self {
		Self { model, workspace_root, scratch, limits, context, user_id }
	}
}

#[derive(Deserialize)]
pub struct Args {
	/// The self-contained task for the child agent.
	task: String,
}

impl<M: CodeModel + 'static> AgentTool for SubagentTool<M> {
	const NAME: &'static str = "code_subagent";
	type Args = Args;
	type Output = String;
	type Error = SubagentError;

	fn description(&self) -> String {
		"Delegate one self-contained coding task to a child agent that works on an ISOLATED \
		 copy-on-write clone of this workspace. The child has the same file tools \
		 (code_read/outline/grep/glob/ast_grep/edit/write/ast_edit) and its edits NEVER touch \
		 the real project. Returns the child's answer, the files it changed and a unified \
		 diff. Use it for risky refactors or to produce a patch in a clean room; to apply \
		 the result, replay the diff through code_edit/code_write yourself."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"properties": {
				"task": {
					"type": "string",
					"description": "The self-contained task for the child agent. It cannot ask follow-up questions; state everything it needs (paths, expected shape, constraints)."
				}
			},
			"required": ["task"],
			"additionalProperties": false
		})
	}

	async fn call(&self, args: Self::Args) -> Result<Self::Output, Self::Error> {
		let task = args.task.trim().to_string();
		if task.is_empty() {
			return Err(SubagentError("task is required".to_string()));
		}
		let started = Instant::now();
		let iso = code_tools::isolate::IsolatedWorkspace::start(&self.workspace_root, &self.scratch)
			.await
			.map_err(SubagentError)?;
		let backend = iso.backend();
		let merged = iso.merged().to_path_buf();

		// The child loop: same tools, fresh edit store, no subagent of its own.
		let outcome = {
			let workspace = CodeWorkspace::new(merged.clone()).map_err(|e| SubagentError(e))?;
			let mut nested =
				crate::logic::code_run::with_web_tools(code_tools::code_toolset(workspace), &self.user_id);
			// Semantic code search reads the REAL parent workspace — the
			// isolated clone has no `.codegraph` index.
			#[cfg(feature = "codegraph")]
			{
				nested = crate::logic::code_run::with_codegraph(
					nested,
					&self.workspace_root.display().to_string(),
				);
			}
			let system = render_system(&merged, nested.get_tool_definitions(), self.context);
			// Nobody consumes the child's events: every send in the loop is
			// best-effort (`let _ =`), so a dropped receiver discards them.
			let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
			drop(rx);
			run_loop(
				&*self.model,
				&nested,
				&system,
				"",
				&task,
				self.limits,
				&CancellationToken::new(),
				&tx,
			)
			.await
		};

		let diff = iso.diff().await;
		let teardown = iso.close().await;

		let (files, unified, diff_error) = match diff {
			Ok(diff) => (diff.files, diff.unified, None),
			Err(err) => (Vec::new(), String::new(), Some(err)),
		};
		let (diff_text, diff_truncated) = cap(&unified, DIFF_MAX_CHARS);
		let error = outcome.error.or(diff_error).or_else(|| teardown.err());
		let tools: Vec<Value> = outcome
			.tools
			.iter()
			.take(TOOL_RECORDS_MAX)
			.map(|record| {
				json!({ "tool": record.tool, "ok": record.ok, "elapsedMs": record.elapsed_ms })
			})
			.collect();
		let files: Vec<Value> = files
			.iter()
			.map(|file| json!({ "path": file.path, "op": file.op.as_str() }))
			.collect();
		Ok(json!({
			"kind": "code_subagent",
			"ok": error.is_none(),
			"task": task,
			"backend": backend,
			"answer": outcome.answer,
			"stopReason": outcome.stop_reason,
			"rounds": outcome.rounds,
			"tools": tools,
			"files": files,
			"diff": diff_text,
			"diffTruncated": diff_truncated,
			"elapsedMs": started.elapsed().as_millis() as u64,
			"error": error,
			"note": NOTE,
		})
		.to_string())
	}
}

/// Truncate to `max` characters on a char boundary; `true` when cut.
fn cap(text: &str, max: usize) -> (String, bool) {
	if text.chars().count() <= max {
		return (text.to_string(), false);
	}
	(text.chars().take(max).collect(), true)
}

/// One string, fed back to the model verbatim as the tool result.
#[derive(Debug)]
pub struct SubagentError(String);

impl std::fmt::Display for SubagentError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(&self.0)
	}
}

impl std::error::Error for SubagentError {}

#[cfg(test)]
mod tests {
	use std::collections::VecDeque;
	use std::pin::Pin;
	use std::sync::Mutex;

	use super::*;

	/// Scripted model: pops one reply per round.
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
		) -> Pin<Box<dyn std::future::Future<Output = Result<ModelReply, String>> + Send + 'a>> {
			let reply = self
				.replies
				.lock()
				.unwrap()
				.pop_front()
				.unwrap_or_else(|| Err("script exhausted".to_string()));
			Box::pin(async move { reply.map(ModelReply::from) })
		}
	}

	fn fence(tool: &str, args: Value) -> String {
		format!("```tool\n{}\n```", json!({ "tool": tool, "args": args }))
	}

	fn limits() -> LoopLimits {
		let mut limits = LoopLimits::for_tier(true);
		limits.max_rounds = 4;
		limits
	}

	#[tokio::test]
	async fn child_edits_stay_in_the_isolated_clone() {
		let dir = tempfile::tempdir().expect("tempdir");
		let root = dir.path().join("project");
		std::fs::create_dir_all(&root).unwrap();
		std::fs::write(root.join("hello.txt"), "hello\n").unwrap();
		let scratch = dir.path().join("scratch");

		let model = Arc::new(ScriptedModel {
			replies: Mutex::new(
				vec![
					Ok(fence(
						"code_write",
						json!({ "path": "child.txt", "content": "from the child\n" }),
					)),
					Ok("created child.txt".to_string()),
				]
				.into(),
			),
		});
		let tool = SubagentTool::new(
			model,
			root.clone(),
			scratch,
			limits(),
			ContextBudget::for_tier(true),
			"test-user".to_string(),
		);
		let output = tool
			.call(Args { task: "create child.txt".to_string() })
			.await
			.expect("subagent ran");
		let envelope: Value = serde_json::from_str(&output).expect("json envelope");
		assert_eq!(envelope["kind"], "code_subagent");
		assert_eq!(envelope["ok"], true, "{envelope}");
		assert_eq!(envelope["answer"], "created child.txt");
		let files = envelope["files"].as_array().expect("files");
		assert!(files.iter().any(|f| f["path"] == "child.txt"), "{files:?}");
		assert!(envelope["diff"].as_str().unwrap().contains("from the child"));

		// The real workspace never saw the child's write.
		assert!(!root.join("child.txt").exists());
		assert_eq!(std::fs::read_to_string(root.join("hello.txt")).unwrap(), "hello\n");
	}

	#[tokio::test]
	async fn empty_task_is_refused_before_any_clone() {
		let dir = tempfile::tempdir().unwrap();
		let model = Arc::new(ScriptedModel { replies: Mutex::new(VecDeque::new()) });
		let tool = SubagentTool::new(
			model,
			dir.path().to_path_buf(),
			dir.path().join("scratch"),
			limits(),
			ContextBudget::for_tier(true),
			"test-user".to_string(),
		);
		let err = tool
			.call(Args { task: "   ".to_string() })
			.await
			.expect_err("empty task");
		assert!(err.to_string().contains("task is required"));
		assert!(!dir.path().join("scratch").exists());
	}
}
