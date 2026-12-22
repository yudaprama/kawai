//! Git checkpoints for the code tier (pure logic; no transport types): a
//! durable, per-turn rollback for the agent's edits that never touches the
//! user's own git state — no branch moves, no index writes, no worktree
//! effects until an explicit restore.
//!
//! A checkpoint is a snapshot of the whole worktree (minus gitignored files,
//! which `git add` never stages) recorded as a commit object on a kawai-owned
//! ref (`refs/kawai/checkpoints`), chained checkpoint → previous checkpoint.
//! The user's `HEAD`, branches, index and worktree are untouched: the snapshot
//! is built through a throwaway index (`GIT_INDEX_FILE`), so the run can
//! checkpoint per settled turn without polluting the project's history, and
//! the user's own uncommitted work rides along unharmed (restoring it back is
//! what a checkpoint is for).
//!
//! Restore is deliberately reversible: before restoring, the CURRENT worktree
//! is checkpointed first (the safety point), so a wrong restore is undone by
//! restoring the safety point. Only commits on the checkpoint chain are
//! restorable — an arbitrary sha is refused.
//!
//! Git runs through the CLI binary (fork-exec, argv only — no shell, so a
//! label or path can never inject). `omp-vcs` (gix) stays parked until this
//! feels heavy.

use std::path::{Path, PathBuf};

use serde::Serialize;

/// The kawai-owned ref holding the checkpoint chain (newest = ref value).
const CHECKPOINT_REF: &str = "refs/kawai/checkpoints";
/// Checkpoints kept on the chain; older ones drop out of reachability (the
/// objects survive until `git gc` prunes them).
const MAX_CHECKPOINTS: usize = 50;
/// Longest checkpoint label (a run goal or the user's message).
const LABEL_MAX_CHARS: usize = 120;
/// Longest patch reported by the diff op.
const PATCH_MAX_CHARS: usize = 8_000;
/// Checkpoints listed by the list op (the UI shows the newest few).
const LIST_LIMIT: usize = 50;

/// `code_git_status` payload: whether the checkpoint facility is usable here.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGitStatus {
	pub git_available: bool,
	pub is_repo: bool,
	pub branch: Option<String>,
	/// Uncommitted+untracked, non-ignored files (`git status --porcelain`).
	pub dirty_files: usize,
	pub checkpoints: usize,
}

/// One checkpoint on the chain (newest first in [`code_git_checkpoints`]).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeCheckpoint {
	/// Commit sha — the id every restore names.
	pub id: String,
	/// First message line: the run's goal prefix, or the user's label.
	pub label: String,
	pub created_at_ms: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeCheckpointList {
	pub checkpoints: Vec<CodeCheckpoint>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGitDiffEntry {
	/// Workspace-relative path.
	pub path: String,
	/// `A` (added since the checkpoint) | `D` (deleted since) | `M`.
	pub status: String,
}

/// `code_git_diff` payload: what changed between a checkpoint and now.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGitDiff {
	pub base: Option<String>,
	pub files: Vec<CodeGitDiffEntry>,
	/// Unified patch, capped (`truncated` when cut).
	pub patch: Option<String>,
	pub truncated: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGitRestoreEntry {
	pub path: String,
	/// `restored` (checkpoint content written back) | `removed` (file created
	/// after the checkpoint).
	pub action: String,
}

/// `code_git_restore` payload. The pre-restore state is itself checkpointed
/// (`safetyId`) — a wrong restore is undone by restoring the safety point.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGitRestore {
	pub restored_to: String,
	pub safety_id: Option<String>,
	pub files: Vec<CodeGitRestoreEntry>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGitCheckpoint {
	pub id: String,
}

/// Run `git` inside `root`; stdout on success, stderr on failure. argv only —
/// every argument reaches the process as one element, so nothing is ever
/// parsed by a shell.
fn run_git(root: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
	std::process::Command::new("git")
		.args(args)
		.current_dir(root)
		.env("GIT_OPTIONAL_LOCKS", "0")
		.output()
}

async fn git(root: &Path, args: &[&str]) -> Result<String, String> {
	let root = root.to_path_buf();
	let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
	let out = tokio::task::spawn_blocking(move || {
		run_git(&root, &args.iter().map(String::as_str).collect::<Vec<_>>())
	})
	.await
	.map_err(|e| format!("git task failed: {e}"))?
	.map_err(|e| e.to_string())?;
	if out.status.success() {
		Ok(String::from_utf8_lossy(&out.stdout).into_owned())
	} else {
		let stderr = String::from_utf8_lossy(&out.stderr);
		Err(stderr.trim().to_owned())
	}
}

/// Blob bytes straight out of a tree (`<tree>:<path>`), for restores.
async fn git_blob(root: &Path, spec: &str) -> Result<Vec<u8>, String> {
	let root = root.to_path_buf();
	let spec = spec.to_owned();
	let out = tokio::task::spawn_blocking(move || run_git(&root, &["cat-file", "blob", &spec]))
		.await
		.map_err(|e| format!("git task failed: {e}"))?
		.map_err(|e| e.to_string())?;
	if out.status.success() {
		Ok(out.stdout)
	} else {
		let stderr = String::from_utf8_lossy(&out.stderr);
		Err(stderr.trim().to_owned())
	}
}

/// Is the `git` binary on PATH at all?
async fn git_available() -> bool {
	tokio::task::spawn_blocking(|| std::process::Command::new("git").arg("--version").output())
		.await
		.map(|out| out.map(|o| o.status.success()).unwrap_or(false))
		.unwrap_or(false)
}

/// Snapshot the worktree into a tree object WITHOUT touching the user's
/// index: the staging happens against a throwaway index file outside the
/// workspace (`git add -A` never stages gitignored files, so `node_modules`,
/// `target` and friends are neither snapshotted nor ever restored).
async fn worktree_tree(root: &Path) -> Result<String, String> {
	let root = root.to_path_buf();
	tokio::task::spawn_blocking(move || {
		// pid + a process-wide counter: concurrent checkpoints (parallel tests,
		// a restore's safety point racing a turn) must never share an index.
		// A timestamp alone collides at clock-tick granularity, and two git
		// processes on one index fail on the `.lock` file.
		static NEXT_INDEX: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
		let index = std::env::temp_dir().join(format!(
			"kawai-index-{}-{}",
			std::process::id(),
			NEXT_INDEX.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
		));
		let staged = std::process::Command::new("git")
			.args(["add", "-A", "--", "."])
			.env("GIT_INDEX_FILE", &index)
			.env("GIT_OPTIONAL_LOCKS", "0")
			.current_dir(&root)
			.output()
			.map_err(|e| e.to_string())?;
		if !staged.status.success() {
			let _ = std::fs::remove_file(&index);
			return Err(String::from_utf8_lossy(&staged.stderr).trim().to_owned());
		}
		let written = std::process::Command::new("git")
			.args(["write-tree"])
			.env("GIT_INDEX_FILE", &index)
			.env("GIT_OPTIONAL_LOCKS", "0")
			.current_dir(&root)
			.output();
		let _ = std::fs::remove_file(&index);
		let written = written.map_err(|e| e.to_string())?;
		if !written.status.success() {
			return Err(String::from_utf8_lossy(&written.stderr).trim().to_owned());
		}
		Ok(String::from_utf8_lossy(&written.stdout).trim().to_owned())
	})
	.await
	.map_err(|e| format!("git task failed: {e}"))?
}

/// The current checkpoint chain head, `None` when there is none yet.
async fn chain_head(root: &Path) -> Option<String> {
	git(root, &["rev-parse", "-q", "--verify", CHECKPOINT_REF])
		.await
		.ok()
		.map(|s| s.trim().to_owned())
		.filter(|s| !s.is_empty())
}

/// Record one checkpoint: worktree tree → commit object (parent = previous
/// checkpoint) → `refs/kawai/checkpoints`. The user's own git state is not
/// read or written beyond listing objects. An identical tree to the current
/// chain head is not committed twice.
async fn create_checkpoint(root: &Path, label: &str) -> Result<String, String> {
	let label: String = {
		let mut owned: String = label.trim().chars().take(LABEL_MAX_CHARS).collect();
		if owned.is_empty() {
			owned = "checkpoint".to_owned();
		}
		owned
	};
	let tree = worktree_tree(root).await?;
	if let Some(head) = chain_head(root).await {
		let head_tree = git(root, &["rev-parse", "--verify", &format!("{head}^{{tree}}")]).await?;
		if head_tree.trim() == tree {
			return Ok(head);
		}
	}
	let parent = chain_head(root).await;
	let mut args: Vec<&str> = vec![
		"-c",
		"user.name=kawai",
		"-c",
		"user.email=kawai@localhost",
		"commit-tree",
		&tree,
		"-m",
		&label,
	];
	if let Some(parent) = &parent {
		args.push("-p");
		args.push(parent);
	}
	let id = git(root, &args).await?.trim().to_owned();
	git(root, &["update-ref", CHECKPOINT_REF, &id]).await?;
	truncate_chain(root).await?;
	Ok(id)
}

/// Keep at most [`MAX_CHECKPOINTS`] commits reachable from the ref.
async fn truncate_chain(root: &Path) -> Result<(), String> {
	let chain = git(root, &["rev-list", CHECKPOINT_REF]).await?;
	let shas: Vec<&str> = chain.lines().map(str::trim).filter(|s| !s.is_empty()).collect();
	if let Some(keep) = shas.get(MAX_CHECKPOINTS) {
		git(root, &["update-ref", CHECKPOINT_REF, keep]).await?;
	}
	Ok(())
}

/// `code_git_status`: whether checkpoints work in the active workspace. A
/// plain directory (no `.git`) is `isRepo: false` — the UI hides the strip.
pub async fn code_git_status(root: &Path) -> CodeGitStatus {
	if !git_available().await {
		return CodeGitStatus {
			git_available: false,
			is_repo: false,
			branch: None,
			dirty_files: 0,
			checkpoints: 0,
		};
	}
	let is_repo = git(root, &["rev-parse", "--is-inside-work-tree"])
		.await
		.map(|out| out.trim() == "true")
		.unwrap_or(false);
	if !is_repo {
		return CodeGitStatus {
			git_available: true,
			is_repo: false,
			branch: None,
			dirty_files: 0,
			checkpoints: 0,
		};
	}
	let branch = git(root, &["rev-parse", "--abbrev-ref", "HEAD"])
		.await
		.ok()
		.map(|s| s.trim().to_owned())
		.filter(|s| !s.is_empty() && s != "HEAD");
	let dirty_files = git(root, &["status", "--porcelain"])
		.await
		.map(|out| out.lines().filter(|l| !l.trim().is_empty()).count())
		.unwrap_or(0);
	let checkpoints = git(root, &["rev-list", "--count", CHECKPOINT_REF])
		.await
		.ok()
		.and_then(|out| out.trim().parse::<usize>().ok())
		.unwrap_or(0);
	CodeGitStatus {
		git_available: true,
		is_repo: true,
		branch,
		dirty_files,
		checkpoints,
	}
}

/// `code_git_checkpoints`: the chain, newest first. No chain yet → empty,
/// not an error — the UI renders an empty strip the same way.
pub async fn code_git_checkpoints(root: &Path) -> Result<CodeCheckpointList, String> {
	let limit = LIST_LIMIT.to_string();
	let log = match git(
		root,
		&[
			"log",
			CHECKPOINT_REF,
			"-n",
			&limit,
			"--format=%H%x1f%ct%x1f%s",
		],
	)
	.await
	{
		Ok(log) => log,
		// The ref names no commits yet.
		Err(missing) if missing.contains("unknown revision")
			|| missing.contains("does not exist")
			|| missing.contains("bad revision") =>
		{
			return Ok(CodeCheckpointList { checkpoints: Vec::new() });
		},
		Err(other) => return Err(other),
	};
	let mut checkpoints = Vec::new();
	for line in log.lines() {
		let mut parts = line.split('\u{1f}');
		let (Some(id), Some(secs), label) = (parts.next(), parts.next(), parts.next()) else {
			continue;
		};
		checkpoints.push(CodeCheckpoint {
			id: id.to_owned(),
			label: label.unwrap_or("").to_owned(),
			created_at_ms: secs.parse::<i64>().unwrap_or(0) * 1000,
		});
	}
	Ok(CodeCheckpointList { checkpoints })
}

/// `code_git_diff`: the worktree against `from` (a checkpoint id; default the
/// newest). No checkpoints yet → an empty diff.
pub async fn code_git_diff(root: &Path, from: Option<&str>) -> Result<CodeGitDiff, String> {
	let base = match from.map(str::trim).filter(|s| !s.is_empty()) {
		Some(id) => Some(id.to_owned()),
		None => chain_head(root).await,
	};
	let Some(base) = base else {
		return Ok(CodeGitDiff {
			base: None,
			files: Vec::new(),
			patch: None,
			truncated: false,
		});
	};
	let base_tree = git(root, &["rev-parse", "--verify", &format!("{base}^{{tree}}")])
		.await?
		.trim()
		.to_owned();
	let cur_tree = worktree_tree(root).await?;
	let raw = git(
		root,
		&[
			"diff-tree",
			"-r",
			"--name-status",
			"--no-renames",
			"-z",
			&base_tree,
			&cur_tree,
		],
	)
	.await?;
	let mut parts = raw.split('\0').filter(|part| !part.is_empty());
	let mut files = Vec::new();
	while let (Some(status), Some(path)) = (parts.next(), parts.next()) {
		files.push(CodeGitDiffEntry {
			path: path.to_owned(),
			status: status.chars().next().unwrap_or('M').to_string(),
		});
	}
	let patch_raw = git(
		root,
		&["diff-tree", "-r", "-p", "--no-renames", &base_tree, &cur_tree],
	)
	.await?;
	let mut truncated = false;
	let patch = if patch_raw.chars().count() > PATCH_MAX_CHARS {
		truncated = true;
		let mut end = PATCH_MAX_CHARS;
		while !patch_raw.is_char_boundary(end) {
			end -= 1;
		}
		Some(format!("{}…", &patch_raw[..end]))
	} else {
		Some(patch_raw)
	};
	Ok(CodeGitDiff {
		base: Some(base),
		files,
		patch: Some(patch.unwrap_or_default()).filter(|p| !p.is_empty()),
		truncated,
	})
}

/// `code_git_commit`: the user's manual checkpoint (the loop's per-turn ones
/// carry the goal as the label).
pub async fn code_git_commit(root: &Path, message: &str) -> Result<CodeGitCheckpoint, String> {
	let id = create_checkpoint(root, message).await?;
	Ok(CodeGitCheckpoint { id })
}

/// `code_git_restore`: bring the worktree back to a checkpoint on the chain.
/// Everything else in the worktree that differs from the checkpoint is part
/// of the restore (added files removed, deleted/modified files written back).
/// The state being discarded is checkpointed FIRST, so the restore itself is
/// undoable.
pub async fn code_git_restore(root: &Path, id: &str) -> Result<CodeGitRestore, String> {
	let id = id.trim();
	if id.is_empty() {
		return Err("checkpoint id is required".to_owned());
	}
	let kind = git(root, &["cat-file", "-t", id]).await?;
	if kind.trim() != "commit" {
		return Err(format!("{id} is not a checkpoint commit"));
	}
	// Only chain members are restorable — never an arbitrary user commit.
	let on_chain = git(root, &["merge-base", "--is-ancestor", id, CHECKPOINT_REF]).await;
	if on_chain.is_err() {
		return Err(format!("{id} is not on the kawai checkpoint chain"));
	}
	// Safety point: the discarded state stays restorable.
	let safety_id = create_checkpoint(root, "sebelum restore").await?;
	let ckpt_tree = git(root, &["rev-parse", "--verify", &format!("{id}^{{tree}}")])
		.await?
		.trim()
		.to_owned();
	let cur_tree = worktree_tree(root).await?;
	let raw = git(
		root,
		&[
			"diff-tree",
			"-r",
			"--name-status",
			"--no-renames",
			"-z",
			&ckpt_tree,
			&cur_tree,
		],
	)
	.await?;
	let mut parts = raw.split('\0').filter(|part| !part.is_empty());
	let mut files = Vec::new();
	while let (Some(status), Some(path)) = (parts.next(), parts.next()) {
		let action = match status.chars().next().unwrap_or('M') {
			// Added after the checkpoint — the restore removes it.
			'A' => {
				let absolute = root.join(path);
				if absolute.is_file() {
					std::fs::remove_file(&absolute)
						.map_err(|e| format!("{}: {e}", absolute.display()))?;
					prune_empty_dirs(root, Path::new(&absolute));
				}
				"removed"
			},
			// Deleted or modified since the checkpoint — the checkpoint
			// content comes back (also covers typechanges).
			_ => {
				let bytes = git_blob(root, &format!("{ckpt_tree}:{path}")).await?;
				let absolute = root.join(path);
				if let Some(parent) = absolute.parent() {
					std::fs::create_dir_all(parent)
						.map_err(|e| format!("{}: {e}", parent.display()))?;
				}
				std::fs::write(&absolute, bytes)
					.map_err(|e| format!("{}: {e}", absolute.display()))?;
				"restored"
			},
		};
		files.push(CodeGitRestoreEntry {
			path: path.to_owned(),
			action: action.to_owned(),
		});
	}
	Ok(CodeGitRestore {
		restored_to: id.to_owned(),
		safety_id: Some(safety_id),
		files,
	})
}

/// Remove now-empty parent directories up to (not including) the workspace
/// root — a restore that deletes a created file should not leave empty dirs.
fn prune_empty_dirs(root: &Path, mut dir: &Path) {
	while let Some(parent) = dir.parent() {
		if parent == root || parent == Path::new("/") {
			break;
		}
		if std::fs::remove_dir(parent).is_err() {
			return;
		}
		dir = parent;
	}
}

/// The loop's per-turn checkpoint: label = the run's goal, so the chain reads
/// like the session. Best-effort by contract — the caller warns and the run
/// is never failed by a checkpoint problem.
pub async fn checkpoint_after_turn(root: &Path, goal: &str) -> Result<String, String> {
	let status = code_git_status(root).await;
	if !status.git_available || !status.is_repo {
		return Ok(String::new());
	}
	let mut label: String = goal
		.trim()
		.lines()
		.next()
		.unwrap_or("run")
		.chars()
		.take(60)
		.collect();
	if label.is_empty() {
		label = "run".to_owned();
	}
	create_checkpoint(root, &label).await
}

/// The op entrypoints: resolve the ACTIVE workspace here (the frontend never
/// sends a path), same rule as `code_revert`.
async fn active_root(user_id: &str) -> Result<PathBuf, String> {
	crate::logic::code::active_workspace_root(user_id)
		.await
		.map(PathBuf::from)
		.ok_or_else(|| "no active workspace — pick a project folder in the Coding tab first".to_owned())
}

pub async fn status(user_id: &str) -> Result<CodeGitStatus, String> {
	let root = active_root(user_id).await?;
	Ok(code_git_status(&root).await)
}

pub async fn checkpoints(user_id: &str) -> Result<CodeCheckpointList, String> {
	let root = active_root(user_id).await?;
	code_git_checkpoints(&root).await
}

pub async fn diff(user_id: &str, from: Option<String>) -> Result<CodeGitDiff, String> {
	let root = active_root(user_id).await?;
	code_git_diff(&root, from.as_deref()).await
}

pub async fn commit(user_id: &str, message: &str) -> Result<CodeGitCheckpoint, String> {
	let root = active_root(user_id).await?;
	code_git_commit(&root, message).await
}

pub async fn restore(user_id: &str, id: &str) -> Result<CodeGitRestore, String> {
	let root = active_root(user_id).await?;
	code_git_restore(&root, id).await
}

#[cfg(all(test, feature = "code"))]
mod tests {
	use super::*;

	/// A temp dir with `git init` done. `git` is assumed on PATH (CI + dev
	/// hosts); a missing binary fails the fixture loudly instead of passing
	/// vacuously.
	async fn repo() -> (tempfile::TempDir, PathBuf) {
		let dir = tempfile::tempdir().expect("tempdir");
		let root = dir.path().to_path_buf();
		git(&root, &["init", "-q"]).await.expect("git init");
		(dir, root)
	}

	async fn write(root: &Path, rel: &str, content: &str) {
		let path = root.join(rel);
		if let Some(parent) = path.parent() {
			std::fs::create_dir_all(parent).expect("mkdir");
		}
		std::fs::write(path, content).expect("write");
	}

	#[tokio::test]
	async fn status_answers_plain_directory_and_repo() {
		let dir = tempfile::tempdir().expect("tempdir");
		let plain = code_git_status(dir.path()).await;
		assert!(plain.git_available, "git is expected on dev/CI hosts");
		assert!(!plain.is_repo);

		let (_dir, root) = repo().await;
		// An unborn HEAD (no user commits yet) still answers isRepo, but no
		// branch name resolves — the user's branch is what we report.
		let fresh = code_git_status(&root).await;
		assert!(fresh.is_repo);
		assert_eq!(fresh.branch, None);
		write(&root, "seed.txt", "seed\n").await;
		git(&root, &["add", "-A"]).await.expect("stage");
		git(&root, &["-c", "user.name=u", "-c", "user.email=u@u", "commit", "-q", "-m", "seed"])
			.await
			.expect("commit");
		let repo_status = code_git_status(&root).await;
		assert!(repo_status.branch.is_some(), "a committed HEAD has a branch");
		assert_eq!(repo_status.dirty_files, 0);
		assert_eq!(repo_status.checkpoints, 0);
	}

	#[tokio::test]
	async fn checkpoint_records_and_lists_the_chain() {
		let (_dir, root) = repo().await;
		write(&root, "src/lib.rs", "fn a() {}\n").await;
		let first = code_git_commit(&root, "first").await.expect("commit");
		let list = code_git_checkpoints(&root).await.expect("list");
		assert_eq!(list.checkpoints.len(), 1);
		assert_eq!(list.checkpoints[0].id, first.id);
		assert_eq!(list.checkpoints[0].label, "first");

		// An identical tree is not committed twice.
		let again = code_git_commit(&root, "second").await.expect("commit");
		assert_eq!(again.id, first.id);
		let list = code_git_checkpoints(&root).await.expect("list");
		assert_eq!(list.checkpoints.len(), 1);

		write(&root, "src/lib.rs", "fn b() {}\n").await;
		let third = code_git_commit(&root, "third").await.expect("commit");
		let list = code_git_checkpoints(&root).await.expect("list");
		assert_eq!(list.checkpoints.len(), 2);
		assert_eq!(list.checkpoints[0].id, third.id, "newest first");
		assert_ne!(list.checkpoints[0].id, list.checkpoints[1].id);
	}

	#[tokio::test]
	async fn restore_reverts_edits_and_removes_created_files() {
		let (_dir, root) = repo().await;
		write(&root, "src/lib.rs", "original\n").await;
		let base = code_git_commit(&root, "base").await.expect("commit");

		write(&root, "src/lib.rs", "edited by the agent\n").await;
		write(&root, "src/created.rs", "new file\n").await;

		let diff = code_git_diff(&root, Some(&base.id)).await.expect("diff");
		let statuses: Vec<(&str, &str)> =
			diff.files.iter().map(|f| (f.path.as_str(), f.status.as_str())).collect();
		assert_eq!(statuses, [("src/created.rs", "A"), ("src/lib.rs", "M")]);

		let restore = code_git_restore(&root, &base.id).await.expect("restore");
		assert_eq!(restore.restored_to, base.id);
		assert!(restore.safety_id.is_some());
		let actions: Vec<(&str, &str)> =
			restore.files.iter().map(|f| (f.path.as_str(), f.action.as_str())).collect();
		assert!(actions.contains(&("src/created.rs", "removed")), "{actions:?}");
		assert!(actions.contains(&("src/lib.rs", "restored")), "{actions:?}");
		assert_eq!(
			std::fs::read_to_string(root.join("src/lib.rs")).expect("restored"),
			"original\n"
		);
		assert!(!root.join("src/created.rs").exists(), "created file removed");

		// The discarded state is restorable through the safety point.
		let safety = restore.safety_id.expect("safety");
		let back = code_git_restore(&root, &safety).await.expect("undo restore");
		assert!(back.files.iter().any(|f| f.path == "src/created.rs" && f.action == "restored"));
		assert_eq!(
			std::fs::read_to_string(root.join("src/lib.rs")).expect("re-restored"),
			"edited by the agent\n"
		);
	}

	#[tokio::test]
	async fn restore_refuses_ids_off_the_chain() {
		let (_dir, root) = repo().await;
		write(&root, "a.txt", "a\n").await;
		// The user's own commit (made directly on HEAD) is not a checkpoint.
		git(&root, &["add", "-A"]).await.expect("stage");
		git(&root, &["-c", "user.name=u", "-c", "user.email=u@u", "commit", "-q", "-m", "user commit"])
			.await
			.expect("commit");
		let head = git(&root, &["rev-parse", "HEAD"]).await.expect("head");
		let err = code_git_restore(&root, head.trim()).await.expect_err("refused");
		assert!(err.contains("not on the kawai checkpoint chain"), "{err}");
	}

	#[tokio::test]
	async fn gitignored_files_are_never_snapshotted_or_restored() {
		let (_dir, root) = repo().await;
		write(&root, ".gitignore", "secret.txt\n").await;
		write(&root, "secret.txt", "hunter2\n").await;
		let base = code_git_commit(&root, "base").await.expect("commit");

		// The ignored file moved between checkpoints: the restore neither
		// resurrects nor deletes it — git never saw it.
		std::fs::remove_file(root.join("secret.txt")).expect("rm ignored");
		write(&root, "tracked.txt", "gone later\n").await;
		let restore = code_git_restore(&root, &base.id).await.expect("restore");
		assert!(
			!restore.files.iter().any(|f| f.path == "secret.txt"),
			"{restore:?}"
		);
		assert!(!root.join("secret.txt").exists(), "ignored stays deleted");
		assert!(!root.join("tracked.txt").exists(), "created-since-checkpoint removed");
	}

	#[tokio::test]
	async fn turn_checkpoint_labels_carry_the_goal_and_skip_non_repos() {
		let dir = tempfile::tempdir().expect("tempdir");
		let skipped = checkpoint_after_turn(dir.path(), "build the thing").await.expect("skip");
		assert_eq!(skipped, String::new(), "no repo → no checkpoint");

		let (_dir, root) = repo().await;
		write(&root, "a.rs", "fn a() {}\n").await;
		let id = checkpoint_after_turn(&root, "perbaiki parser\nbaris kedua").await.expect("checkpoint");
		assert!(!id.is_empty());
		let list = code_git_checkpoints(&root).await.expect("list");
		assert_eq!(list.checkpoints[0].label, "perbaiki parser");
	}
}
