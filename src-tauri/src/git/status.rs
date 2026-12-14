use crate::git::cmd::repo_git_command;

use crate::error::{AppError, AppResult};
use crate::model::{FileEntry, RepoStatus};

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::process::Stdio;

/// Working-tree status. NUL-delimited records preserve literal filename punctuation.
pub fn status(path: &str) -> AppResult<RepoStatus> {
    let out = repo_git_command(path)
        .args([
            "-c",
            "status.renameLimit=5000",
            "status",
            "--porcelain=v1",
            "-z",
            "--branch",
            "--find-renames",
            "--untracked-files=all",
        ])
        .output()
        .map_err(|e| AppError::Git(format!("failed to run git: {e}")))?;

    if !out.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }

    let mut st = parse_status(&out.stdout);
    detect_unstaged_renames(path, &mut st);

    // Use the full symbolic branch name where available.
    if let Some(b) = super::current_branch(path) {
        st.branch = Some(b);
    }

    st.merge_in_progress = repo_git_command(path)
        .args(["rev-parse", "-q", "--verify", "MERGE_HEAD"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    let gd = git_dir(path);
    if let Some(directory) = &gd {
        let git_active = directory.join("rebase-merge").exists() || directory.join("rebase-apply").exists();
        let (stack_pending, abort_only) = super::rebase_stack::stack_rebase_state(directory, git_active);
        st.rebase_in_progress = git_active || stack_pending;
        st.rebase_abort_only = abort_only;
    }
    st.sequencer = gd
        .as_ref()
        .map(|b| {
            if b.join("CHERRY_PICK_HEAD").exists() {
                "cherry-pick"
            } else if b.join("REVERT_HEAD").exists() {
                "revert"
            } else {
                super::ops::single_no_commit_sequence(b).unwrap_or("")
            }
        })
        .unwrap_or("")
        .to_string();
    if !st.conflicted.is_empty()
        && gd.as_deref().and_then(super::ops::single_no_commit_sequence) == Some(st.sequencer.as_str())
    {
        st.sequencer_stageable_submodules = super::ops::stageable_sequencer_submodules(path)?;
    }

    Ok(st)
}

/// Read just the affected path after an index mutation. Avoid the repository-wide
/// scan and rename matching while the user is resolving individual conflicts.
pub fn file_status(path: &str, file: &str) -> AppResult<RepoStatus> {
    let output = repo_git_command(path)
        .args([
            "--literal-pathspecs",
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--",
            file,
        ])
        .output()?;
    if !output.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    Ok(parse_status(&output.stdout))
}

/// Resolve the repo's `.git` directory (absolute), or None.
pub(super) fn git_dir(path: &str) -> Option<std::path::PathBuf> {
    let out = repo_git_command(path)
        .args(["rev-parse", "--git-dir"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let gd = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if std::path::Path::new(&gd).is_absolute() {
        Some(std::path::PathBuf::from(gd))
    } else {
        Some(std::path::Path::new(path).join(gd))
    }
}

/// Parse the `## ` branch header (already stripped of the prefix) into
/// (branch, upstream, ahead, behind).
fn parse_branch_line(rest: &str) -> (Option<String>, Option<String>, u32, u32) {
    if rest.starts_with("HEAD (no branch)") {
        return (Some("HEAD (detached)".into()), None, 0, 0);
    }
    if let Some(name) = rest.strip_prefix("No commits yet on ") {
        return (Some(name.trim().to_string()), None, 0, 0);
    }
    let mut parts = rest.splitn(2, "...");
    let branch = parts.next().unwrap_or("").trim().to_string();
    let mut upstream = None;
    let mut ahead = 0;
    let mut behind = 0;
    if let Some(rem) = parts.next() {
        upstream = Some(rem.split(" [").next().unwrap_or(rem).trim().to_string());
        if let Some((_, bracket)) = rem.split_once('[') {
            for token in bracket.trim_end_matches(']').split(", ") {
                if let Some(n) = token.strip_prefix("ahead ") {
                    ahead = n.trim().parse().unwrap_or(0);
                } else if let Some(n) = token.strip_prefix("behind ") {
                    behind = n.trim().parse().unwrap_or(0);
                }
            }
        }
    }
    (Some(branch), upstream, ahead, behind)
}

fn parse_status(bytes: &[u8]) -> RepoStatus {
    let output = String::from_utf8_lossy(bytes);
    let mut records = output.split_terminator('\0');
    let mut status = RepoStatus::default();
    while let Some(record) = records.next() {
        if let Some(header) = record.strip_prefix("## ") {
            let (branch, upstream, ahead, behind) = parse_branch_line(header);
            status.branch = branch;
            status.upstream = upstream;
            status.ahead = ahead;
            status.behind = behind;
            continue;
        }
        let Some(path) = record.get(3..) else {
            continue;
        };
        let index = record.as_bytes()[0] as char;
        let worktree = record.as_bytes()[1] as char;
        let old_path = if matches!(index, 'R' | 'C') || matches!(worktree, 'R' | 'C') {
            records.next().map(str::to_owned)
        } else {
            None
        };
        let entry = |code: String, staged: bool, old_path| FileEntry {
            path: path.to_owned(),
            old_path,
            status: code,
            staged,
        };
        match (index, worktree) {
            ('?', '?') => status.untracked.push(entry("??".into(), false, None)),
            ('!', '!') => {}
            ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D') => {
                status
                    .conflicted
                    .push(entry(format!("{index}{worktree}"), false, None));
            }
            _ => {
                if index != ' ' {
                    let source = if matches!(index, 'R' | 'C') {
                        old_path.clone()
                    } else {
                        None
                    };
                    status.staged.push(entry(index.to_string(), true, source));
                }
                if worktree != ' ' {
                    let source = if matches!(worktree, 'R' | 'C') {
                        old_path
                    } else {
                        None
                    };
                    status
                        .unstaged
                        .push(entry(worktree.to_string(), false, source));
                }
            }
        }
    }
    status
}

fn detect_unstaged_renames(path: &str, status: &mut RepoStatus) {
    if status.untracked.is_empty() || !status.unstaged.iter().any(|entry| entry.status == "D") {
        return;
    }
    let Some(renames) = probe_renames(path, status) else {
        return;
    };
    let sources: HashSet<_> = renames.values().map(String::as_str).collect();
    status
        .unstaged
        .retain(|entry| entry.status != "D" || !sources.contains(entry.path.as_str()));
    status
        .untracked
        .retain(|entry| !renames.contains_key(&entry.path));
    status
        .unstaged
        .extend(renames.into_iter().map(|(path, old_path)| FileEntry {
            path,
            old_path: Some(old_path),
            status: "R".into(),
            staged: false,
        }));
    status
        .unstaged
        .sort_by(|left, right| left.path.cmp(&right.path));
}

fn probe_renames(path: &str, status: &RepoStatus) -> Option<HashMap<String, String>> {
    let index = repo_git_command(path)
        .args(["rev-parse", "--path-format=absolute", "--git-path", "index"])
        .output()
        .ok()?;
    if !index.status.success() {
        return None;
    }
    let directory = tempfile::tempdir().ok()?;
    let probe = directory.path().join("index");
    let index_path = std::str::from_utf8(&index.stdout)
        .ok()?
        .trim_end_matches(['\r', '\n']);
    std::fs::copy(index_path, &probe).ok()?;
    let mut intent = repo_git_command(path)
        .env("GIT_INDEX_FILE", &probe)
        .args([
            "--literal-pathspecs",
            "add",
            "--intent-to-add",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut input = Vec::new();
    for entry in &status.untracked {
        input.extend(entry.path.as_bytes());
        input.push(0);
    }
    let written = intent.stdin.take()?.write_all(&input);
    let exit = intent.wait().ok()?;
    written.ok()?;
    if !exit.success() {
        return None;
    }

    let out = repo_git_command(path)
        .env("GIT_INDEX_FILE", &probe)
        .args([
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
            "-l5000",
            "--name-status",
            "-z",
            "--diff-filter=R",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let deleted: HashSet<_> = status
        .unstaged
        .iter()
        .filter(|row| row.status == "D")
        .map(|row| row.path.as_str())
        .collect();
    let untracked: HashSet<_> = status
        .untracked
        .iter()
        .map(|row| row.path.as_str())
        .collect();
    let text = std::str::from_utf8(&out.stdout).ok()?;
    let mut records = text.split_terminator('\0');
    let mut renames = HashMap::new();
    while let Some(code) = records.next() {
        let old = records.next()?;
        let new = records.next()?;
        if code.starts_with('R') && deleted.contains(old) && untracked.contains(new) {
            renames.insert(new.to_owned(), old.to_owned());
        }
    }
    Some(renames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_is_atomic_for_literal_paths_with_glob_characters() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().to_str().unwrap();
        let original = "old [file].txt";
        let moved = "new [file].txt";
        let run = |arguments: &[&str]| {
            let output = repo_git_command(path).args(arguments).output().unwrap();
            assert!(
                output.status.success(),
                "git {arguments:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        run(&["init", "-b", "main"]);
        run(&["config", "user.name", "Test"]);
        run(&["config", "user.email", "test@example.com"]);
        std::fs::write(home.path().join(original), "line one\nline two\n").unwrap();
        run(&["--literal-pathspecs", "add", "--", original]);
        run(&["commit", "-m", "root"]);
        std::fs::rename(home.path().join(original), home.path().join(moved)).unwrap();

        let index = home.path().join(".git/index");
        let before = std::fs::read(&index).unwrap();
        let unstaged = status(path).unwrap();
        assert_eq!(unstaged.unstaged.len(), 1);
        assert!(unstaged.untracked.is_empty());
        assert_eq!(unstaged.unstaged[0].path, moved);
        assert_eq!(unstaged.unstaged[0].old_path.as_deref(), Some(original));
        assert_eq!(std::fs::read(&index).unwrap(), before);

        let rename = [original.to_owned(), moved.to_owned()];
        super::super::stage::stage(path, &rename).unwrap();
        let staged = status(path).unwrap();
        assert_eq!(staged.staged.len(), 1);
        assert_eq!(staged.staged[0].status, "R");
        assert_eq!(staged.staged[0].old_path.as_deref(), Some(original));
        super::super::stage::unstage(path, &rename).unwrap();
        let restored = status(path).unwrap();
        assert!(restored.staged.is_empty());
        assert_eq!(restored.unstaged[0].old_path.as_deref(), Some(original));
    }

    #[test]
    fn parses_a_rename_followed_by_untracked_literal_arrow_path() {
        let result = parse_status(
            b"## main...origin/main [ahead 2]\0R  destination\0source\0?? literal -> value\0",
        );
        assert_eq!(result.ahead, 2);
        assert_eq!(result.staged[0].old_path.as_deref(), Some("source"));
        assert_eq!(result.untracked[0].path, "literal -> value");
    }
}
