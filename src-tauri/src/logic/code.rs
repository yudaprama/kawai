//! Vibe-coding workspace registry (pure logic; no transport types): the
//! user-picked project directory the `builtin.coder` agent's tools are bound
//! to. One row per directory, exactly one active — the agent's toolset
//! builder resolves the active root here at composition time, so the model
//! can never supply a path outside it.

use serde::Serialize;

/// One known workspace directory.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeWorkspaceInfo {
    pub path: String,
    pub label: String,
    pub active: bool,
    pub last_used_at: i64,
}

/// `code_get_workspace` payload: the active workspace (if any) plus the
/// recent picks, active first then newest.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeWorkspaceState {
    pub active: Option<CodeWorkspaceInfo>,
    pub recent: Vec<CodeWorkspaceInfo>,
}

/// Label from a path: the directory's final component.
fn label_of(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| path.to_string())
}

/// `code_set_workspace`: validate `path` is an existing directory, upsert the
/// row, and make it the single active workspace. Returns the full state
/// (re-read, so the label the UI shows is the stored one).
pub async fn code_set_workspace(user_id: &str, path: &str) -> Result<CodeWorkspaceState, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("path is required".to_owned());
    }
    let dir = std::path::PathBuf::from(trimmed);
    if !dir.is_absolute() {
        return Err(format!("workspace path must be absolute: {trimmed}"));
    }
    let meta = tokio::fs::metadata(&dir)
        .await
        .map_err(|e| format!("{trimmed}: {e}"))?;
    if !meta.is_dir() {
        return Err(format!("{trimmed}: not a directory"));
    }
    // Canonicalize so the same folder picked via symlink vs real path lands on
    // one row (and the jail the tools enforce sees one spelling).
    let canonical = dir
        .canonicalize()
        .map_err(|e| format!("{trimmed}: {e}"))?
        .to_string_lossy()
        .into_owned();
    let label = label_of(&canonical);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let conn = kawai_db::db_connection(user_id)
        .await
        .map_err(|e| format!("open local db: {e}"))?;
    conn.execute(
        "INSERT INTO code_workspaces (path, label, active, last_used_at) VALUES (?, ?, 1, ?)
         ON CONFLICT(path) DO UPDATE SET label = excluded.label, active = 1, last_used_at = excluded.last_used_at",
        libsql::params![canonical.as_str(), label.as_str(), now],
    )
    .await
    .map_err(|e| format!("save workspace: {e}"))?;
    conn.execute(
        "UPDATE code_workspaces SET active = CASE WHEN path = ? THEN 1 ELSE 0 END",
        libsql::params![canonical.as_str()],
    )
    .await
    .map_err(|e| format!("activate workspace: {e}"))?;
    drop(conn);
    code_get_workspace(user_id).await
}

/// `code_get_workspace`: the active workspace + recent picks (10, active
/// first then newest). A row whose directory vanished is still listed — the
/// UI offers re-picking; the agent toolset refuses it at bind time.
pub async fn code_get_workspace(user_id: &str) -> Result<CodeWorkspaceState, String> {
    let conn = kawai_db::db_connection(user_id)
        .await
        .map_err(|e| format!("open local db: {e}"))?;
    let mut rows = conn
        .query(
            "SELECT path, label, active, last_used_at FROM code_workspaces
             ORDER BY active DESC, last_used_at DESC LIMIT 10",
            (),
        )
        .await
        .map_err(|e| format!("read workspaces: {e}"))?;

    let mut recent = Vec::new();
    let mut active = None;
    while let Some(row) = rows
        .next()
        .await
        .map_err(|e| format!("read workspaces: {e}"))?
    {
        let path: String = row.get(0).map_err(|e| e.to_string())?;
        let label: String = row.get(1).map_err(|e| e.to_string())?;
        let is_active: i64 = row.get(2).map_err(|e| e.to_string())?;
        let last_used_at: i64 = row.get(3).map_err(|e| e.to_string())?;
        let info = CodeWorkspaceInfo {
            path,
            label,
            active: is_active != 0,
            last_used_at,
        };
        if info.active {
            active = Some(info.clone());
        }
        recent.push(info);
    }
    Ok(CodeWorkspaceState { active, recent })
}

/// The active workspace root for toolset binding — `None` when the user has
/// not picked one (or the row's directory vanished). The agent then serves
/// without code tools; its persona explains how to pick a workspace.
pub async fn active_workspace_root(user_id: &str) -> Option<String> {
    let state = code_get_workspace(user_id).await.ok()?;
    let active = state.active?;
    let dir = std::path::PathBuf::from(&active.path);
    tokio::fs::metadata(&dir)
        .await
        .ok()
        .filter(|m| m.is_dir())
        .map(|_| active.path)
}

/// `code_revert` payload: what happened to the file.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeRevertOutcome {
    /// Workspace-relative path, as requested.
    pub path: String,
    /// `restored` (pre-image written back) or `deleted` (created file removed).
    pub action: String,
    /// Restored byte length; absent for deletes.
    pub bytes: Option<usize>,
}

/// `code_revert`: undo the code tier's change to one workspace file — restore
/// the oldest retained pre-image, or delete a file the run created. The tier
/// runs without write confirmations (autonomy by design), so this op is the
/// review surface's action button, not a gate.
///
/// The undo history lives in the in-process shared edit store
/// (`code_tools::CodeWorkspace::shared`), so the path resolves against the
/// user's ACTIVE workspace here and the store itself re-checks the jail.
///
/// No web route, deliberately (same family as the device-wallet ops): the
/// store is process-local desktop state and the `web` build does not compile
/// the `code` feature at all — a route would always answer the stub error.
pub async fn code_revert(user_id: &str, path: &str, remove: bool) -> Result<CodeRevertOutcome, String> {
    #[cfg(feature = "code")]
    {
        let root = active_workspace_root(user_id)
            .await
            .ok_or_else(|| "no active workspace — pick a project folder in the Coding tab first".to_owned())?;
        let root = std::path::PathBuf::from(root);
        let outcome = if remove {
            code_tools::forget_file(&root, path).await?
        } else {
            code_tools::revert_file(&root, path).await?
        };
        Ok(CodeRevertOutcome {
            path: outcome.path,
            action: outcome.action.to_owned(),
            bytes: outcome.bytes,
        })
    }
    #[cfg(not(feature = "code"))]
    {
        let _ = (user_id, path, remove);
        Err("the coding lane is not available in this build".to_owned())
    }
}

/// One workspace file path (`code_files`).
#[cfg(feature = "code")]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeFileInfo {
    pub path: String,
    pub size: Option<u64>,
}

/// `code_files` payload: capped path list for the composer's @-mention
/// autocomplete.
#[cfg(feature = "code")]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeFileList {
    pub files: Vec<CodeFileInfo>,
    pub truncated: bool,
}

/// `code_files`: gitignore-aware path lookup over the ACTIVE workspace for
/// the composer's @-autocomplete (`code_tools::glob::list_files` — the
/// `code_glob` engine, no EditStore involvement). `query` is a literal
/// fragment; empty lists the top level. Feature `code` — the lookup reads
/// the coder's workspace, nothing else.
#[cfg(feature = "code")]
pub async fn code_files(user_id: &str, query: &str) -> Result<CodeFileList, String> {
    let root = active_workspace_root(user_id)
        .await
        .ok_or_else(|| "no active workspace".to_string())?;
    let (files, truncated) = code_tools::glob::list_files(std::path::Path::new(&root), query, 30).await?;
    Ok(CodeFileList {
        files: files
            .into_iter()
            .map(|f| CodeFileInfo { path: f.path, size: f.size })
            .collect(),
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_dir() -> String {
        let dir = std::env::temp_dir().join(format!(
            "kawai_code_ws_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.to_string_lossy().into_owned()
    }

    fn canonical(path: &str) -> String {
        std::fs::canonicalize(path).unwrap().to_string_lossy().into_owned()
    }

    #[tokio::test]
    async fn workspace_registry_round_trip_and_empty_state() {
        // Empty state on a fresh user dir FIRST: code_get_workspace answers
        // an empty store without error and the agent binds no root.
        let fresh_user = unique_dir();
        let state = code_get_workspace(&fresh_user).await.expect("get");
        assert!(state.active.is_none());
        assert!(state.recent.is_empty());
        assert!(active_workspace_root(&fresh_user).await.is_none());

        let user = unique_dir();
        let project_a = unique_dir();
        let project_b = unique_dir();

        let state = code_set_workspace(&user, &project_a).await.expect("set a");
        let active = state.active.expect("a active");
        let canon_a = canonical(&project_a);
        assert_eq!(active.path, canon_a);
        // The label is the directory's FINAL COMPONENT on every platform.
        // Splitting the string on '/' is not portable: a Windows canonical
        // path is a `\\?\C:\…` verbatim path containing no '/', so that split
        // answers the whole path and the assertion compares a name against a
        // path.
        assert_eq!(
            active.label,
            std::path::Path::new(&canon_a)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .expect("the temp dir has a name")
        );
        assert_eq!(state.recent.len(), 1);

        // Second pick: A stays listed, B becomes the single active.
        let state = code_set_workspace(&user, &project_b).await.expect("set b");
        assert_eq!(state.recent.len(), 2);
        let actives: Vec<&CodeWorkspaceInfo> = state.recent.iter().filter(|w| w.active).collect();
        assert_eq!(actives.len(), 1, "exactly one active after swap");
        assert_eq!(actives[0].path, canonical(&project_b));
        assert_eq!(
            state.active.as_ref().expect("b active").path,
            canonical(&project_b)
        );

        // Re-picking A activates it again (upsert, no duplicate row).
        let state = code_set_workspace(&user, &project_a).await.expect("re-set a");
        assert_eq!(state.recent.len(), 2);
        assert_eq!(
            state.active.as_ref().expect("a re-active").path,
            canonical(&project_a)
        );

        // Refusals.
        assert!(code_set_workspace(&user, "relative/path").await.is_err());
        assert!(code_set_workspace(&user, "").await.is_err());
        let file_dir = unique_dir();
        let file = format!("{file_dir}/f.txt");
        std::fs::write(&file, b"x").unwrap();
        assert!(code_set_workspace(&user, &file).await.is_err(), "file is not a dir");

        // Hygiene: the temp dirs created above (test DBs leak ~100 KB each).
        for dir in [user, project_a, project_b, file_dir, fresh_user] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
