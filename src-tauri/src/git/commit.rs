//! Commit detail + file diffs for the detail sidebar (SPEC §6.9).
//! M1: sourced from system `git`. Diffs are returned as unified-diff text.

use crate::git::cmd::repo_git_command;

use crate::error::{AppError, AppResult};
use crate::model::{CommitDetail, DiffSides, FileEntry};

const US: char = '\u{1f}';

fn run(path: &str, args: &[&str]) -> AppResult<std::process::Output> {
    repo_git_command(path)
        .args(args)
        .output()
        .map_err(|e| AppError::Git(format!("git: {e}")))
}

/// Metadata + changed files for a commit.
pub fn commit_detail(path: &str, sha: &str) -> AppResult<CommitDetail> {
    let fmt = format!("%H{US}%s{US}%b{US}%an{US}%ae{US}%at{US}%P{US}%G?{US}%GS");
    let meta = run(path, &["show", "-s", &format!("--format={fmt}"), sha])?;
    if !meta.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&meta.stderr).trim().to_string(),
        ));
    }
    let text = String::from_utf8_lossy(&meta.stdout);
    let f: Vec<&str> = text.trim_end().split(US).collect();

    let parents: Vec<String> = f
        .get(6)
        .map(|p| p.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default();
    let files = commit_files(path, sha, parents.len() >= 2)?;

    Ok(CommitDetail {
        sha: f.first().unwrap_or(&"").to_string(),
        summary: f.get(1).unwrap_or(&"").to_string(),
        body: f.get(2).unwrap_or(&"").trim().to_string(),
        author: f.get(3).unwrap_or(&"").to_string(),
        email: f.get(4).unwrap_or(&"").to_string(),
        time: f.get(5).and_then(|s| s.trim().parse().ok()).unwrap_or(0),
        parents,
        signature: signature_label(f.get(7).copied().unwrap_or("")),
        signer: f.get(8).unwrap_or(&"").trim().to_string(),
        files,
    })
}

/// Map git's `%G?` signature code to a stable label for the UI.
fn signature_label(code: &str) -> String {
    match code.trim() {
        "G" => "good",
        "B" => "bad",
        "U" => "unknown", // good signature, unknown validity
        "X" | "Y" => "expired",
        "R" => "revoked",
        _ => "", // "N" (none) or "E" (cannot check)
    }
    .to_string()
}

/// Files changed by a commit. `--root` makes the first commit list its files;
/// merges show nothing via plain diff-tree, so diff against the first parent
/// to list what the merge introduced on the first-parent line.
fn commit_files(path: &str, sha: &str, is_merge: bool) -> AppResult<Vec<FileEntry>> {
    let parent = format!("{sha}^1");
    let out = if is_merge {
        run(
            path,
            &[
                "-c",
                "core.quotePath=false",
                "diff",
                "--name-status",
                "--find-renames",
                "-l5000",
                "-r",
                "-z",
                &parent,
                sha,
            ],
        )?
    } else {
        run(
            path,
            &[
                "-c",
                "core.quotePath=false",
                "diff-tree",
                "--no-commit-id",
                "--name-status",
                "--find-renames",
                "-l5000",
                "-r",
                "-z",
                "--root",
                sha,
            ],
        )?
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let parts: Vec<&str> = stdout.split('\0').filter(|s| !s.is_empty()).collect();

    let mut files = Vec::new();
    let mut i = 0;
    while i < parts.len() {
        let code = parts[i].chars().next().unwrap_or('?');
        // Renames/copies are STATUS, OLD, NEW; everything else STATUS, PATH.
        if code == 'R' || code == 'C' {
            if let Some(newp) = parts.get(i + 2) {
                files.push(FileEntry {
                    path: newp.to_string(),
                    old_path: parts.get(i + 1).map(|p| p.to_string()),
                    status: code.to_string(),
                    staged: false,
                });
            }
            i += 3;
        } else {
            if let Some(p) = parts.get(i + 1) {
                files.push(FileEntry {
                    path: p.to_string(),
                    old_path: None,
                    status: code.to_string(),
                    staged: false,
                });
            }
            i += 2;
        }
    }
    Ok(files)
}

/// A patch for a selection ordered newest to oldest.
pub fn range_patch(path: &str, commits: &[String], working_tree: bool) -> AppResult<Vec<u8>> {
    fn output(path: &str, args: &[&str]) -> AppResult<Vec<u8>> {
        let out = run(path, args)?;
        if !out.status.success() {
            return Err(AppError::Git(String::from_utf8_lossy(&out.stderr).trim().into()));
        }
        Ok(out.stdout)
    }

    if (!working_tree && commits.is_empty()) || commits.iter().any(|sha| {
        !matches!(sha.len(), 40 | 64) || !sha.bytes().all(|byte| byte.is_ascii_hexdigit())
    }) {
        return Err(AppError::Git("Expected commit IDs for the range".into()));
    }
    let base = if let (Some(newest), Some(oldest)) = (commits.first(), commits.last()) {
        if working_tree && String::from_utf8_lossy(&output(path, &["rev-parse", "HEAD"])?).trim() != newest {
            return Err(AppError::Git("The selection must start at HEAD to include the working tree".into()));
        }
        let limit = format!("--max-count={}", commits.len());
        let chain = output(path, &["rev-list", "--first-parent", &limit, newest])?;
        let consecutive = String::from_utf8_lossy(&chain).lines().eq(commits.iter().map(String::as_str));
        if consecutive {
            let parents = output(path, &["rev-list", "--parents", "-1", oldest])?;
            Some(match String::from_utf8_lossy(&parents).split_whitespace().nth(1) {
                Some(parent) => parent.to_owned(),
                None => String::from_utf8_lossy(&output(path, &["mktree"])?).trim().to_owned(),
            })
        } else if commits.len() == 2 && !working_tree {
            // With two separate commits, compare their snapshots directly.
            Some(oldest.to_owned())
        } else {
            return Err(AppError::Git("Select two commits or a consecutive first-parent range".into()));
        }
    } else {
        None
    };
    let options = ["--binary", "--no-ext-diff", "--no-textconv", "--no-color", "--src-prefix=a/", "--dst-prefix=b/"];
    if working_tree {
        // Start from the staging area so a staged deletion followed by an
        // ignored replacement is still a deletion in the combined patch.
        let temp = tempfile::tempdir()?;
        let index = temp.path().join("index");
        let index_path = output(path, &["rev-parse", "--path-format=absolute", "--git-path", "index"])?;
        let index_path = std::str::from_utf8(&index_path)
            .map_err(|error| AppError::Git(format!("Could not read the Git index path: {error}")))?
            .trim_end_matches(['\r', '\n']);
        match std::fs::copy(index_path, &index) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let staged = |args: &[&str]| -> AppResult<Vec<u8>> {
            let out = repo_git_command(path)
                .env("GIT_INDEX_FILE", &index)
                .args(["-c", "core.splitIndex=false"])
                .args(args).output()?;
            if !out.status.success() {
                return Err(AppError::Git(String::from_utf8_lossy(&out.stderr).trim().into()));
            }
            Ok(out.stdout)
        };
        if !staged(&["ls-files", "--unmerged", "-z"])?.is_empty() {
            return Err(AppError::Git("Resolve merge conflicts before exporting a patch with working changes".into()));
        }
        staged(&["add", "--all", "--", ":/"])?;
        let mut args = vec!["diff", "--cached"];
        args.extend(options);
        args.extend(base.as_deref());
        args.push("--");
        return staged(&args);
    }
    let mut args = vec!["diff"];
    args.extend(options);
    args.extend(base.as_deref());
    args.extend(commits.first().map(String::as_str));
    args.push("--");
    output(path, &args)
}

/// Unified diff for one file as introduced by `sha`.
pub fn commit_diff(path: &str, sha: &str, file: &str) -> AppResult<String> {
    let out = run(
        path,
        &[
            "-c",
            "core.quotePath=false",
            "show",
            "--format=",
            "--no-color",
            sha,
            "--",
            file,
        ],
    )?;
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Unified diff for one working-directory file against HEAD.
/// Falls back to a no-index diff for untracked files.
pub fn wip_diff(path: &str, file: &str) -> AppResult<String> {
    let tracked = run(
        path,
        &["-c", "core.quotePath=false", "diff", "--no-color", "HEAD", "--", file],
    )?;
    let text = String::from_utf8_lossy(&tracked.stdout).to_string();
    if !text.trim().is_empty() {
        return Ok(text);
    }
    // Untracked file: diff against /dev/null (exit code is non-zero but valid).
    let untracked = run(
        path,
        &["-c", "core.quotePath=false", "diff", "--no-color", "--no-index", "--", "/dev/null", file],
    )?;
    Ok(String::from_utf8_lossy(&untracked.stdout).to_string())
}

/// Old + new contents of a file for a side-by-side diff. For the WIP node the
/// "old" side is HEAD and the "new" side is the working-tree file.
pub fn diff_sides(path: &str, sha: &str, file: &str, old_path: Option<&str>) -> AppResult<DiffSides> {
    let old = old_path.unwrap_or(file);
    let (old, old_bin, new, new_bin) = if sha == super::graph::WIP_SHA {
        let (o, ob) = show_side(path, &format!("HEAD:{old}"));
        let (n, nb) = read_working(path, file);
        (o, ob, n, nb)
    } else {
        let (o, ob) = show_side(path, &format!("{sha}^:{old}"));
        let (n, nb) = show_side(path, &format!("{sha}:{file}"));
        (o, ob, n, nb)
    };
    let binary = old_bin || new_bin;
    Ok(DiffSides {
        old_text: if binary { String::new() } else { old },
        new_text: if binary { String::new() } else { new },
        binary,
    })
}

/// Contents of `<rev>` (e.g. "HEAD:path" or "sha^:path"); empty if it doesn't exist.
fn show_side(path: &str, rev: &str) -> (String, bool) {
    match repo_git_command(path)
        .args(["-c", "core.quotePath=false", "show", rev])
        .output()
    {
        Ok(out) if out.status.success() => bytes_to_text(&out.stdout),
        _ => (String::new(), false),
    }
}

/// Working-tree file contents; empty if missing (deleted).
fn read_working(path: &str, file: &str) -> (String, bool) {
    match std::fs::read(std::path::Path::new(path).join(file)) {
        Ok(bytes) => bytes_to_text(&bytes),
        Err(_) => (String::new(), false),
    }
}

/// (text, is_binary). Treats any NUL byte as binary.
fn bytes_to_text(bytes: &[u8]) -> (String, bool) {
    if bytes.contains(&0) {
        (String::new(), true)
    } else {
        (String::from_utf8_lossy(bytes).into_owned(), false)
    }
}

#[cfg(test)]
mod range_tests {
    use super::*;

    #[test]
    fn range_patch_shows_net_changes_and_keeps_real_index() {
        let temp = tempfile::tempdir().unwrap();
        let fixture = temp.path();
        let path = fixture.to_str().unwrap();
        let git = |args: &[&str]| {
            let out = run(path, args).unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
        };
        git(&["init", "-b", "main"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.com"]);
        std::fs::write(fixture.join("base"), "base\n").unwrap();
        let unborn = range_patch(path, &[], true).unwrap();
        assert!(String::from_utf8_lossy(&unborn).contains("+base"));
        assert_eq!(git(&["status", "--porcelain"]), "?? base");
        git(&["add", "base"]);
        git(&["commit", "-m", "root"]);
        let root = git(&["rev-parse", "HEAD"]);
        assert!(String::from_utf8_lossy(&range_patch(path, &[root], false).unwrap()).contains("+base"));

        std::fs::write(fixture.join("temporary"), "temporary\n").unwrap();
        git(&["add", "temporary"]);
        git(&["commit", "-m", "addition"]);
        let older = git(&["rev-parse", "HEAD"]);
        std::fs::write(fixture.join("scratch"), "working only\n").unwrap();
        let working = range_patch(path, &[], true).unwrap();
        let patch = String::from_utf8_lossy(&working);
        assert!(patch.contains("+working only") && !patch.contains("temporary"));
        std::fs::remove_file(fixture.join("scratch")).unwrap();
        git(&["rm", "temporary"]);
        git(&["commit", "-m", "removal"]);
        let newer = git(&["rev-parse", "HEAD"]);
        let comparison = range_patch(path, &[newer.clone(), older.clone()], false).unwrap();
        assert!(comparison.is_empty());
        let third = git(&["rev-parse", "HEAD~2"]);
        let reverse = range_patch(path, &[third, older.clone()], false).unwrap();
        assert!(String::from_utf8_lossy(&reverse).contains("-temporary"));
        let range = [newer, older];
        assert!(range_patch(path, &range, false).unwrap().is_empty());

        std::fs::write(fixture.join("base"), "staged\n").unwrap();
        git(&["add", "base"]);
        let staged = git(&["diff", "--cached"]);
        std::fs::write(fixture.join("base"), "working\n").unwrap();
        std::fs::write(fixture.join("untracked"), "new\n").unwrap();
        let bytes = range_patch(path, &range, true).unwrap();
        let patch = String::from_utf8_lossy(&bytes);
        assert!(patch.contains("+working") && patch.contains("+new"));
        assert!(!patch.contains("temporary"));
        assert_eq!(git(&["diff", "--cached"]), staged);
        git(&["update-index", "--split-index"]);
        git(&["rm", "--cached", "-f", "--", "base"]);
        std::fs::write(fixture.join(".git/info/exclude"), "/base\n").unwrap();
        std::fs::write(fixture.join("base"), "private ignored replacement\n").unwrap();
        let staged = git(&["diff", "--cached"]);
        assert!(!git(&["rev-parse", "--shared-index-path"]).is_empty());
        let index = fixture.join(".git/index");
        let before = std::fs::read(&index).unwrap();
        let bytes = range_patch(path, &range, true).unwrap();
        assert_eq!(std::fs::read(index).unwrap(), before);
        let patch = String::from_utf8_lossy(&bytes);
        assert!(patch.contains("deleted file mode") && patch.contains("-base"));
        assert!(!patch.contains("private ignored replacement"));
        assert_eq!(git(&["diff", "--cached"]), staged);
    }
}
