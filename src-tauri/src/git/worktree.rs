//! Worktree management (SPEC §6.7) — the base unit for agent sessions (§10).

use std::path::{Path, PathBuf};
use crate::git::cmd::repo_git_command;

use crate::error::{AppError, AppResult};
use crate::model::Worktree;

fn run(path: &str, args: &[&str]) -> AppResult<()> {
    let out = repo_git_command(path)
        .args(args)
        .output()
        .map_err(|e| AppError::Git(format!("git: {e}")))?;
    if !out.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(())
}

/// All worktrees of the repo; the first one is the primary worktree.
pub fn worktree_list(path: &str) -> AppResult<Vec<Worktree>> {
    let mut list = worktree_entries(path)?;
    for w in &mut list {
        let (ahead, behind, changes) = worktree_summary(&w.path);
        w.ahead = ahead;
        w.behind = behind;
        w.changes = changes;
    }
    Ok(list)
}

pub(super) fn worktree_entries(path: &str) -> AppResult<Vec<Worktree>> {
    let out = repo_git_command(path)
        .args(["worktree", "list", "--porcelain", "-z"])
        .output()
        .map_err(|e| AppError::Git(format!("git: {e}")))?;
    if !out.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout);

    let mut list = Vec::new();
    let mut cur: Option<Worktree> = None;
    for line in text.split_terminator('\0') {
        if let Some(p) = line.strip_prefix("worktree ") {
            if let Some(w) = cur.take() {
                list.push(w);
            }
            cur = Some(Worktree {
                path: p.to_string(),
                branch: None,
                head: String::new(),
                locked: false,
                is_main: list.is_empty(),
                ahead: 0,
                behind: 0,
                changes: 0,
            });
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            if let Some(w) = cur.as_mut() {
                w.head = h.to_string();
            }
        } else if let Some(b) = line.strip_prefix("branch ") {
            if let Some(w) = cur.as_mut() {
                w.branch = Some(b.trim_start_matches("refs/heads/").to_string());
            }
        } else if line == "locked" || line.starts_with("locked ") {
            if let Some(w) = cur.as_mut() {
                w.locked = true;
            }
        }
    }
    if let Some(w) = cur.take() {
        list.push(w);
    }
    Ok(list)
}

pub(super) fn reserved_branch(path: &str) -> Option<String> {
    // During a rebase or bisect, Git detaches HEAD but still reserves the
    // branch for the linked worktree. Porcelain lists only the detached HEAD.
    let output = repo_git_command(path).args(["rev-parse", "--absolute-git-dir"]).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let directory = std::path::Path::new(std::str::from_utf8(&output.stdout).ok()?.trim_end_matches(['\r', '\n']));
    for file in ["rebase-merge/head-name", "rebase-apply/head-name", "BISECT_START"] {
        if let Ok(value) = std::fs::read_to_string(directory.join(file)) {
            let branch = value.trim_end_matches(['\r', '\n']);
            if let Some(name) = branch.strip_prefix("refs/heads/") {
                return Some(name.to_owned());
            }
            if file == "BISECT_START" && !branch.is_empty() {
                return Some(branch.to_owned());
            }
        }
    }
    None
}

/// Resolve an explicitly selected worktree within the current repository.
pub fn existing_worktree(path: &str, requested: &str) -> AppResult<Worktree> {
    let candidate = Path::new(requested).canonicalize()?;
    let worktree = worktree_entries(path)?.into_iter().find(|tree| {
        Path::new(&tree.path).canonicalize().is_ok_and(|directory| directory == candidate)
    }).ok_or_else(|| AppError::Git("This worktree does not belong to the selected repository".into()))?;
    let common_directory = |directory: &str| -> AppResult<PathBuf> {
        let out = repo_git_command(directory)
            .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
            .output()?;
        if !out.status.success() {
            return Err(AppError::Git("The worktree is no longer available".into()));
        }
        let root = String::from_utf8_lossy(&out.stdout);
        Ok(Path::new(root.trim_end_matches(['\r', '\n'])).canonicalize()?)
    };
    let top = repo_git_command(&worktree.path)
        .args(["rev-parse", "--show-toplevel"])
        .output()?;
    if !top.status.success() || !Path::new(String::from_utf8_lossy(&top.stdout).trim_end_matches(['\r', '\n']))
        .canonicalize().is_ok_and(|directory| directory == candidate)
    {
        return Err(AppError::Git("The worktree is no longer available".into()));
    }
    if common_directory(path)? != common_directory(&worktree.path)? {
        return Err(AppError::Git("The worktree now belongs to a different repository".into()));
    }
    Ok(worktree)
}

/// (ahead, behind, uncommitted-change-count) for a worktree, via one `git status`.
fn worktree_summary(wt: &str) -> (u32, u32, u32) {
    let Ok(out) = repo_git_command(wt)
        .args(["status", "--porcelain=v1", "--branch"])
        .output()
    else {
        return (0, 0, 0);
    };
    if !out.status.success() {
        return (0, 0, 0);
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let (mut ahead, mut behind, mut changes) = (0u32, 0u32, 0u32);
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            if let Some((_, bracket)) = rest.split_once('[') {
                for tok in bracket.trim_end_matches(']').split(", ") {
                    if let Some(n) = tok.strip_prefix("ahead ") {
                        ahead = n.trim().parse().unwrap_or(0);
                    } else if let Some(n) = tok.strip_prefix("behind ") {
                        behind = n.trim().parse().unwrap_or(0);
                    }
                }
            }
        } else if !line.is_empty() {
            changes += 1;
        }
    }
    (ahead, behind, changes)
}

/// Sibling directory name for a worktree of `name` (slashes flattened).
fn worktree_path(repo: &str, name: &str) -> AppResult<PathBuf> {
    let repo = Path::new(repo);
    let parent = repo
        .parent()
        .ok_or_else(|| AppError::Git("repo has no parent dir".into()))?;
    let base = repo
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("repo");
    Ok(parent.join(format!("{base}--{}", name.replace('/', "-"))))
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NewWorktreeBranch {
    Available,
    Invalid,
    Exists,
    Occupied,
}

pub fn validate_new_worktree_branch(path: &str, name: &str) -> AppResult<NewWorktreeBranch> {
    if name.is_empty() || name.starts_with('-') || name == "HEAD" || name.contains('\0') {
        return Ok(NewWorktreeBranch::Invalid);
    }
    let reference = format!("refs/heads/{name}");
    let format = repo_git_command(path).args(["check-ref-format", &reference]).output()?;
    if !format.status.success() {
        return Ok(NewWorktreeBranch::Invalid);
    }

    let refs = repo_git_command(path)
        .args(["for-each-ref", "--format=%(refname)", "refs/heads"]).output()?;
    if !refs.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&refs.stderr).trim().to_owned()));
    }
    let prefix = format!("{reference}/");
    if String::from_utf8_lossy(&refs.stdout).lines().any(|existing| {
        existing == reference || existing.starts_with(&prefix)
            || reference.strip_prefix(existing).is_some_and(|suffix| suffix.starts_with('/'))
    }) {
        return Ok(NewWorktreeBranch::Exists);
    }
    match std::fs::symlink_metadata(worktree_path(path, name)?) {
        Ok(_) => Ok(NewWorktreeBranch::Occupied),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(NewWorktreeBranch::Available),
        Err(error) => Err(error.into()),
    }
}

/// Add a worktree. `create` makes a new branch `name`; otherwise checks out the
/// existing branch `name`. Returns the new worktree path.
pub fn worktree_add(path: &str, name: &str, create: bool, base: Option<&str>) -> AppResult<String> {
    let wt = worktree_path(path, name)?;
    let wt_str = wt.to_str().ok_or_else(|| AppError::Git("bad path".into()))?;
    if create {
        run(path, &["worktree", "add", "-b", name, "--", wt_str, base.unwrap_or("HEAD")])?;
    } else {
        run(path, &["worktree", "add", wt_str, name])?;
    }
    Ok(wt_str.to_string())
}

pub fn worktree_remove(path: &str, wt_path: &str, force: bool) -> AppResult<()> {
    if force {
        run(path, &["worktree", "remove", "--force", wt_path])
    } else {
        run(path, &["worktree", "remove", wt_path])
    }
}

pub fn worktree_lock(path: &str, wt_path: &str, lock: bool) -> AppResult<()> {
    run(path, &["worktree", if lock { "lock" } else { "unlock" }, wt_path])
}

pub fn worktree_prune(path: &str) -> AppResult<()> {
    run(path, &["worktree", "prune"])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(dir: &Path, args: &[&str]) {
        assert!(
            repo_git_command(dir).args(args).output().unwrap().status.success(),
            "git {args:?}"
        );
    }

    #[test]
    fn rejects_invalid_existing_and_path_colliding_agent_branches() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let p = repo.to_str().unwrap();
        g(&repo, &["init", "-b", "main"]);
        g(&repo, &["config", "user.name", "Test"]);
        g(&repo, &["config", "user.email", "test@example.com"]);
        g(&repo, &["commit", "--allow-empty", "-m", "root"]);
        g(&repo, &["branch", "feature/existing"]);

        assert_eq!(validate_new_worktree_branch(p, "feature/existing").unwrap(), NewWorktreeBranch::Exists);
        assert_eq!(validate_new_worktree_branch(p, "feature").unwrap(), NewWorktreeBranch::Exists);
        assert_eq!(validate_new_worktree_branch(p, "main/sub").unwrap(), NewWorktreeBranch::Exists);
        assert_eq!(validate_new_worktree_branch(p, "bad..ref").unwrap(), NewWorktreeBranch::Invalid);
        assert_eq!(validate_new_worktree_branch(p, "feature/fresh").unwrap(), NewWorktreeBranch::Available);
        std::fs::create_dir(temp.path().join("repo--feature-fresh")).unwrap();
        assert_eq!(validate_new_worktree_branch(p, "feature/fresh").unwrap(), NewWorktreeBranch::Occupied);
    }

    #[test]
    fn worktree_add_list_remove() {
        let dir = std::env::temp_dir().join(format!("gitmage-wt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_str().unwrap();
        g(&dir, &["init", "-q"]);
        g(&dir, &["config", "user.email", "t@t"]);
        g(&dir, &["config", "user.name", "t"]);
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "base"]);
        g(&dir, &["tag", "release/2026/long-version-name"]);
        std::fs::write(dir.join("a.txt"), "newer\n").unwrap();
        g(&dir, &["commit", "-qam", "newer"]);

        assert_eq!(worktree_list(p).unwrap().len(), 1, "only main initially");

        let wt = worktree_add(p, "agent/test", true, Some("refs/tags/release/2026/long-version-name")).unwrap();
        let list = worktree_list(p).unwrap();
        assert_eq!(list.len(), 2, "main + new worktree");
        assert!(list[0].is_main);
        assert!(list.iter().any(|w| w.branch.as_deref() == Some("agent/test")));
        assert!(std::path::Path::new(&wt).exists());
        assert_eq!(crate::git::read_test_text(Path::new(&wt).join("a.txt")), "x\n");
        assert_eq!(existing_worktree(p, &wt).unwrap().branch.as_deref(), Some("agent/test"));
        assert!(existing_worktree(p, &dir.join("a.txt").to_string_lossy()).is_err());


        worktree_remove(p, &wt, true).unwrap();
        assert_eq!(worktree_list(p).unwrap().len(), 1, "back to main only");

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&wt);
    }
}
