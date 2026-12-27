//! Project context for the coding loop's system prompt — the kawai counterpart
//! of oh-my-pi's `project-prompt.md`: repository rule files (`AGENTS.md`,
//! `CLAUDE.md`, `AGENTS.override.md`, `.cursorrules`) loaded once per run,
//! nested rule files surfaced as `<dir-context>`, and a bounded workspace tree
//! (newest mtime first, depth ≤ 3, per-directory cap 12, 120-line cap).
//!
//! Everything here is read-only, synchronous, and bounded by a per-run
//! [`ContextBudget`]: the cloud tier carries the rule files WHOLE (oh-my-pi
//! parity — a 3% slice of the rulebook is where wrong repo facts come from),
//! capped only against pathological multi-megabyte files; the on-device tier
//! keeps the tight caps its small KV window needs. The skipped
//! dependency/build/hidden directories and the hard line cap on the tree are
//! tier-independent. The rendered block is stable across the rounds of one
//! run (the model sees the same prefix every round), so the bigger cloud
//! block stays prompt-cache-friendly.

use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Rule files loaded from the workspace root when present.
const CONTEXT_FILE_NAMES: &[&str] = &["AGENTS.md", "CLAUDE.md", "AGENTS.override.md", ".cursorrules"];
/// How much rule-file text one run injects — picked by tier
/// ([`ContextBudget::for_tier`]).
#[derive(Clone, Copy)]
pub(crate) struct ContextBudget {
    per_file_chars: usize,
    total_chars: usize,
}

/// Cloud tier: the rulebook rides in full. This repo's own AGENTS.md is
/// ~238k chars; the caps only stop a pathological multi-megabyte file from
/// blowing the provider context window (~400k chars ≈ 100k tokens).
const CLOUD_PER_FILE_CHARS: usize = 300_000;
const CLOUD_TOTAL_CHARS: usize = 400_000;
/// On-device tier: matched to the device loop's 14k transcript budget and the
/// local engine's small KV window — a full-size rulebook would overflow the
/// prefill before the first round.
const DEVICE_PER_FILE_CHARS: usize = 8_000;
const DEVICE_TOTAL_CHARS: usize = 12_000;

impl ContextBudget {
    pub(crate) fn for_tier(remote: bool) -> Self {
        if remote {
            Self { per_file_chars: CLOUD_PER_FILE_CHARS, total_chars: CLOUD_TOTAL_CHARS }
        } else {
            Self { per_file_chars: DEVICE_PER_FILE_CHARS, total_chars: DEVICE_TOTAL_CHARS }
        }
    }
}
/// Directories never walked by the tree or the dir-context scan.
const SKIP_NAMES: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    ".git",
    ".next",
    ".turbo",
    ".venv",
    "venv",
    "__pycache__",
];

/// Depth below the root included in the workspace tree (root itself 0).
const TREE_MAX_DEPTH: usize = 3;
/// Per-directory child cap (newest first).
const TREE_PER_DIR: usize = 12;
/// Hard line cap for the rendered tree.
const TREE_LINE_CAP: usize = 120;

/// Render the `<project-context>` block for `root`. Empty when the root is not
/// a readable directory, so a missing workspace simply contributes no block.
pub(crate) fn render_project_context(root: &Path, budget: ContextBudget) -> String {
    if !root.is_dir() {
        return String::new();
    }
    let ignored = load_ignored(root);
    let mut walk = TreeWalk {
        lines: Vec::new(),
        dir_context: Vec::new(),
        truncated: false,
    };
    walk.visit(root, "", 0, &ignored);

    let mut out = String::new();
    out.push_str("<project-context>\n<workstation>\n");
    out.push_str(&format!(
        "- OS: {} ({})\n",
        os_label(),
        std::env::consts::ARCH
    ));
    out.push_str(&format!("- Workspace: {}\n", root.display()));
    out.push_str("</workstation>\n");

    // Repo rule files: root-level context files, capped per file and total.
    let mut files: Vec<(String, String)> = Vec::new();
    let mut used = 0usize;
    for name in CONTEXT_FILE_NAMES {
        if used >= budget.total_chars {
            break;
        }
        let path = root.join(name);
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let total = raw.chars().count();
        let cap = budget.per_file_chars.min(budget.total_chars - used);
        let mut body: String = raw.chars().take(cap).collect();
        if total > cap {
            body.push_str(&format!("\n… (truncated: {cap} of {total} chars)"));
        }
        used += body.chars().count();
        files.push(((*name).to_string(), body));
    }
    if !files.is_empty() {
        out.push_str("<repo-rules>\nMUST follow these context files for all tasks:\n");
        for (path, content) in &files {
            out.push_str(&format!("<file path=\"{path}\">\n{content}\n</file>\n"));
        }
        out.push_str("</repo-rules>\n");
    }

    if !walk.dir_context.is_empty() {
        out.push_str(
            "<dir-context>\nSome directories may have rules; deeper rules override higher ones.\n\
             Before changes in these directories, MUST read:\n",
        );
        for path in walk.dir_context.iter().take(20) {
            out.push_str(&format!("- {path}\n"));
        }
        if walk.dir_context.len() > 20 {
            out.push_str(&format!("- … ({} more)\n", walk.dir_context.len() - 20));
        }
        out.push_str("</dir-context>\n");
    }

    if !files.is_empty() || !walk.dir_context.is_empty() {
        out.push_str(
            "Context files above auto-loaded. NEVER `grep`/`glob` for `AGENTS.md`, `CLAUDE.md`, \
             `.cursorrules`, or similar agent/context files: relevant files already in context; \
             others noise.\n",
        );
    }

    if !walk.lines.is_empty() {
        out.push_str(&format!(
            "<workspace-tree>\nWorking-directory layout: newest mtime first; depth ≤ {TREE_MAX_DEPTH}.\n"
        ));
        for line in &walk.lines {
            out.push_str(line);
            out.push('\n');
        }
        if walk.truncated {
            out.push_str(
                "Some entries elided to shorten tree — use `code_glob`/`code_read` for the rest.\n",
            );
        }
        out.push_str("</workspace-tree>\n");
    }

    out.push_str("</project-context>\n");
    out
}

fn os_label() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macOS",
        "windows" => "Windows",
        "linux" => "Linux",
        "android" => "Android",
        "ios" => "iOS",
        other => other,
    }
}

/// Root `.gitignore` literals we can honour cheaply: plain file/dir names,
/// no negation or glob patterns. Anything fancy is left to the tools.
fn load_ignored(root: &Path) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(root.join(".gitignore")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        if line.contains('*') || line.contains('?') || line.contains('[') || line.contains('/') {
            continue;
        }
        let name = line.trim_end_matches('/');
        if !name.is_empty() {
            out.push(name.to_string());
        }
    }
    out
}

struct TreeWalk {
    lines: Vec<String>,
    dir_context: Vec<String>,
    truncated: bool,
}

struct Entry {
    name: String,
    is_dir: bool,
    mtime: u128,
}

impl TreeWalk {
    fn visit(&mut self, dir: &Path, rel_prefix: &str, depth: usize, ignored: &[String]) {
        if depth >= TREE_MAX_DEPTH {
            return;
        }
        let Ok(read) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<Entry> = read
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || SKIP_NAMES.contains(&name.as_str()) {
                    return None;
                }
                if ignored.iter().any(|g| g == &name) {
                    return None;
                }
                let Ok(ft) = e.file_type() else {
                    return None;
                };
                let mtime = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                Some(Entry {
                    name,
                    is_dir: ft.is_dir(),
                    mtime,
                })
            })
            .collect();
        entries.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.name.cmp(&b.name)));
        if entries.len() > TREE_PER_DIR {
            entries.truncate(TREE_PER_DIR);
            self.truncated = true;
        }
        let indent = "  ".repeat(depth);
        for entry in entries {
            if self.lines.len() >= TREE_LINE_CAP {
                self.truncated = true;
                return;
            }
            let rel = if rel_prefix.is_empty() {
                entry.name.clone()
            } else {
                format!("{rel_prefix}/{}", entry.name)
            };
            if entry.is_dir {
                self.lines.push(format!("{indent}{}/", entry.name));
                self.visit(&dir.join(&entry.name), &rel, depth + 1, ignored);
            } else {
                self.lines.push(format!("{indent}{}", entry.name));
                if CONTEXT_FILE_NAMES.contains(&entry.name.as_str()) {
                    self.dir_context.push(rel);
                }
            }
        }
    }
}
