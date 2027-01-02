//! Agent-callable safety points for the Coding loop: `code_checkpoint` and
//! `code_rewind` (omp's checkpoint/rewind parity, built on kawai's existing
//! git checkpoint chain in [`super::code_git`]).
//!
//! Safety model:
//! - `code_checkpoint` only ADDS a snapshot on kawai's own ref
//!   (`refs/kawai/checkpoints`) — the user's branch, index and worktree are
//!   untouched, identical to the per-turn checkpoints and the UI button.
//! - `code_rewind` is restricted to checkpoints the agent explicitly created
//!   in the SAME run ([`RunCheckpoints`]) — the model can never roll the
//!   workspace back to an arbitrary older user checkpoint. The discarded
//!   state is itself safety-checkpointed by `code_git_restore`, so even a
//!   mistaken rewind stays recoverable from the Checkpoints panel.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use kawai_tools::{AgentTool, ToolError};
use serde::Deserialize;
use serde_json::{json, Value};

use super::code_git;

/// Checkpoint ids the agent explicitly created during one coding run.
/// Cheaply cloneable (shared inner map) so both tools in the same toolset
/// share one registry.
#[derive(Default, Clone)]
pub struct RunCheckpoints(Arc<Mutex<Vec<String>>>);

impl RunCheckpoints {
    pub fn new() -> Self {
        Self::default()
    }

    fn add(&self, id: String) {
        let mut guard = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.push(id);
    }

    fn contains(&self, id: &str) -> bool {
        let guard = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.iter().any(|existing| existing == id)
    }

    fn latest(&self) -> Option<String> {
        let guard = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.last().cloned()
    }
}

// ── code_checkpoint ─────────────────────────────────────────────────────────

/// Arguments for [`CodeCheckpointTool`].
#[derive(Debug, Deserialize)]
pub struct CheckpointArgs {
    /// Short human label for the restore point.
    #[serde(default)]
    pub label: Option<String>,
}

/// Save a named restore point before risky exploratory edits.
pub struct CodeCheckpointTool {
    root: PathBuf,
    run: RunCheckpoints,
}

impl CodeCheckpointTool {
    pub fn new(root: impl Into<PathBuf>, run: RunCheckpoints) -> Self {
        Self { root: root.into(), run }
    }
}

impl AgentTool for CodeCheckpointTool {
    const NAME: &'static str = "code_checkpoint";
    type Args = CheckpointArgs;
    type Output = Value;
    type Error = ToolError;

    fn description(&self) -> String {
        "Save a named RESTORE POINT of the workspace BEFORE a risky multi-file change, a big \
         refactor, or an experiment you might undo. Cheap and safe: it snapshots onto kawai's \
         own git ref and never touches the user's branch, index or working files. Returns the \
         checkpoint id. Later call `code_rewind` with that id (or omit it for the newest \
         checkpoint you created this run) to roll the workspace back to this exact state."
            .to_owned()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "label": { "type": "string", "description": "Short label for the checkpoint, e.g. \"before auth refactor\"." }
            }
        })
    }

    async fn call(&self, args: Self::Args) -> Result<Self::Output, Self::Error> {
        let label = args
            .label
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "agent checkpoint".to_owned());
        let checkpoint = code_git::code_git_commit(&self.root, &label)
            .await
            .map_err(ToolError)?;
        self.run.add(checkpoint.id.clone());
        Ok(json!({
            "kind": "code_checkpoint",
            "id": checkpoint.id,
            "label": label,
        }))
    }
}

// ── code_rewind ─────────────────────────────────────────────────────────────

/// Arguments for [`CodeRewindTool`].
#[derive(Debug, Deserialize)]
pub struct RewindArgs {
    /// Explicit checkpoint id. Omit to rewind to the newest checkpoint this
    /// run created.
    #[serde(default)]
    pub checkpoint_id: Option<String>,
}

/// Restore the workspace to a checkpoint created earlier in the same run.
pub struct CodeRewindTool {
    root: PathBuf,
    run: RunCheckpoints,
}

impl CodeRewindTool {
    pub fn new(root: impl Into<PathBuf>, run: RunCheckpoints) -> Self {
        Self { root: root.into(), run }
    }
}

impl AgentTool for CodeRewindTool {
    const NAME: &'static str = "code_rewind";
    type Args = RewindArgs;
    type Output = Value;
    type Error = ToolError;

    fn description(&self) -> String {
        "Restore the workspace files to a `code_checkpoint` created earlier in THIS run — \
         discarding edits made after it (files created afterwards are removed, edited files \
         are written back). The discarded state is itself safety-checkpointed first, so a \
         wrong rewind is recoverable. Only checkpoints from `code_checkpoint` in this run are \
         accepted. After rewinding, RE-READ every file before editing: line numbers and edit \
         tags changed. Use this instead of manually undoing many edits after a failed experiment."
            .to_owned()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "checkpoint_id": { "type": "string", "description": "Checkpoint id from an earlier code_checkpoint result. Omit for the newest run checkpoint." }
            }
        })
    }

    async fn call(&self, args: Self::Args) -> Result<Self::Output, Self::Error> {
        let target = match args
            .checkpoint_id
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
        {
            Some(id) => {
                if !self.run.contains(&id) {
                    return Err(ToolError(format!(
                        "checkpoint {id} was not created by `code_checkpoint` in this run — only run checkpoints can be rewound; use the Checkpoints panel to restore older ones"
                    )));
                }
                id
            }
            None => self.run.latest().ok_or_else(|| {
                ToolError(
                    "no `code_checkpoint` exists in this run yet — call code_checkpoint before code_rewind"
                        .to_owned(),
                )
            })?,
        };

        let restore = code_git::code_git_restore(&self.root, &target)
            .await
            .map_err(ToolError)?;
        let mut value = serde_json::to_value(&restore)
            .map_err(|e| ToolError(format!("serialize restore result: {e}")))?;
        if let Some(object) = value.as_object_mut() {
            object.insert("kind".to_owned(), json!("code_rewind"));
        }
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_registry_tracks_only_its_own_checkpoints() {
        let run = RunCheckpoints::new();
        assert_eq!(run.latest(), None);
        run.add("cp-1".to_owned());
        run.add("cp-2".to_owned());
        assert!(run.contains("cp-1"));
        assert!(run.contains("cp-2"));
        assert!(!run.contains("cp-old"));
        assert_eq!(run.latest().as_deref(), Some("cp-2"));
    }

    #[test]
    fn registries_are_independent_across_runs() {
        let a = RunCheckpoints::new();
        let b = RunCheckpoints::new();
        a.add("only-a".to_owned());
        assert!(a.contains("only-a"));
        assert!(!b.contains("only-a"));
    }
}
