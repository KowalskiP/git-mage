//! Per-file history and blame (SPEC: file history / blame). Shells out to
//! `git log --follow` and `git blame --line-porcelain`; parsing is factored so
//! the porcelain reader can be unit-tested on sample output.

use crate::git::cmd::repo_git_command;

use crate::error::{AppError, AppResult};
use crate::model::{BlameLine, FileLog};

fn history_path(path: &str, file: &str) -> AppResult<String> {
    let entry = format!("HEAD:{file}");
    let head = repo_git_command(path).args(["cat-file", "-e", &entry]).output()?;
    if head.status.success() {
        return Ok(file.to_owned());
    }

    // An unstaged rename's source may itself be the destination of a staged
    // rename. Follow that index-to-HEAD step before asking Git for history.
    let staged = repo_git_command(path)
        .args(["diff", "--cached", "--no-ext-diff", "--no-textconv", "--find-renames",
            "-l5000", "--name-status", "--diff-filter=R", "-z", "--"])
        .output()?;
    if staged.status.success() {
        let mut records = staged.stdout.split(|byte| *byte == 0);
        while let (Some(status), Some(old), Some(new)) = (records.next(), records.next(), records.next()) {
            if status.starts_with(b"R") && new == file.as_bytes() {
                return std::str::from_utf8(old).map(str::to_owned)
                    .map_err(|error| AppError::Git(format!("Could not read the previous filename: {error}")));
            }
        }
    }
    Ok(file.to_owned())
}

/// Commits that touched the historical path, keeping the path used by each revision.
pub fn file_history(path: &str, file: &str, rev: &str, limit: u32) -> AppResult<Vec<FileLog>> {
    let file = if rev.is_empty() { history_path(path, file)? } else { file.to_owned() };
    let limit_arg = format!("-n{limit}");
    let mut args = vec![
        "--literal-pathspecs",
        "log",
        "--follow",
        "--name-status",
        "-z",
        "--format=%x00%H%x00%s%x00%an%x00%at",
        &limit_arg,
    ];
    if !rev.is_empty() {
        args.push("--end-of-options");
        args.push(rev);
    }
    args.extend(["--", &file]);
    let out = repo_git_command(path).args(args).output()?;
    if !out.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ));
    }
    Ok(parse_log(&String::from_utf8_lossy(&out.stdout), &file))
}

fn parse_log(output: &str, file: &str) -> Vec<FileLog> {
    let mut records = output.split_terminator('\0').peekable();
    let mut history = Vec::new();
    let mut current = file;
    while let Some(separator) = records.next() {
        if !separator.is_empty() {
            continue;
        }
        let (Some(sha), Some(summary), Some(author), Some(time)) = (
            records.next(),
            records.next(),
            records.next(),
            records.next(),
        ) else {
            break;
        };
        let mut path_at_commit = current;
        let mut deleted = false;
        while records.peek().is_some_and(|record| !record.is_empty()) {
            let code = records.next().unwrap_or_default().trim_start_matches('\n');
            let Some(name) = records.next() else { break };
            if code.starts_with(['R', 'C']) {
                let Some(destination) = records.next() else {
                    break;
                };
                path_at_commit = destination;
                current = name;
            } else {
                path_at_commit = name;
                deleted |= code.starts_with('D');
            }
        }
        history.push(FileLog {
            sha: sha.to_owned(),
            summary: summary.to_owned(),
            author: author.to_owned(),
            time: time.parse().unwrap_or_default(),
            file: path_at_commit.to_owned(),
            deleted,
        });
    }
    history
}

/// Blame with working-tree contents against the previous tracked path after a rename.
pub fn blame_at(
    path: &str,
    file: &str,
    rev: &str,
    old_path: Option<&str>,
) -> AppResult<Vec<BlameLine>> {
    let mut command = repo_git_command(path);
    command.args(["--literal-pathspecs", "blame", "--line-porcelain"]);
    if rev.is_empty() {
        let tracked = history_path(path, old_path.unwrap_or(file))?;
        if tracked != file {
            command.arg("--contents").arg(std::path::Path::new(path).join(file));
        }
        command.args(["--", &tracked]);
    } else {
        if rev.starts_with('-') {
            return Err(AppError::Git("Expected a revision for blame".into()));
        }
        command.args([rev, "--", file]);
    }
    let out = command.output()?;
    if !out.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ));
    }
    Ok(parse_blame(&String::from_utf8_lossy(&out.stdout)))
}

/// Parse `git blame --line-porcelain`. Each line is a block: a header
/// (`<sha> <orig> <final> [group]`), repeated metadata (author, author-time…),
/// then a TAB-prefixed content line that closes the block.
fn parse_blame(s: &str) -> Vec<BlameLine> {
    let mut out = Vec::new();
    let mut sha = String::new();
    let mut author = String::new();
    let mut time: i64 = 0;
    let mut line_no: u32 = 0;

    for l in s.lines() {
        if let Some(rest) = l.strip_prefix('\t') {
            line_no += 1;
            out.push(BlameLine {
                line: line_no,
                sha: sha.chars().take(8).collect(),
                author: author.clone(),
                time,
                content: rest.to_string(),
            });
        } else if let Some(a) = l.strip_prefix("author-time ") {
            time = a.trim().parse().unwrap_or(0);
        } else if let Some(a) = l.strip_prefix("author ") {
            author = a.to_string();
        } else if is_header(l) {
            sha = l.split(' ').next().unwrap_or("").to_string();
        }
    }
    out
}

/// A blame block header starts with a 40-hex sha followed by a space + digits.
fn is_header(l: &str) -> bool {
    let mut parts = l.split(' ');
    match parts.next() {
        Some(first) => {
            matches!(first.len(), 40 | 64) && first.bytes().all(|b| b.is_ascii_hexdigit())
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn g(dir: &Path, args: &[&str]) {
        assert!(
            repo_git_command(dir)
                .args(args)
                .output()
                .unwrap()
                .status
                .success(),
            "git {args:?}"
        );
    }

    #[test]
    fn parses_log_records() {
        let raw = concat!(
            "\0abc123\0fix bug\0Ann\0", "1700000000\0\nR100\0old\0new\0",
            "\0def456\0init\0Bob\0", "1600000000\0\nA\0old\0",
        );
        let log = parse_log(raw, "new");
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].sha, "abc123");
        assert_eq!(log[0].summary, "fix bug");
        assert_eq!(log[0].author, "Ann");
        assert_eq!(log[0].time, 1_700_000_000);
    }

    #[test]
    fn parses_line_porcelain_blame() {
        let raw = "\
0123456789012345678901234567890123456789 1 1 1
author Ann
author-time 1700000000
author-tz +0000
summary first
	first line
0123456789012345678901234567890123456789 2 2
author Ann
author-time 1700000000
	second line
";
        let lines = parse_blame(raw);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].line, 1);
        assert_eq!(lines[0].sha, "01234567");
        assert_eq!(lines[0].author, "Ann");
        assert_eq!(lines[0].content, "first line");
        assert_eq!(lines[1].line, 2);
        assert_eq!(lines[1].content, "second line");
    }

    #[test]
    fn history_and_blame_follow_a_worktree_rename_and_earlier_committed_rename() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let path = dir.to_str().unwrap();
        g(dir, &["init", "-q"]);
        g(dir, &["config", "user.email", "a@a"]);
        g(dir, &["config", "user.name", "Ann"]);
        std::fs::write(dir.join("old.txt"), "existing line\n").unwrap();
        g(dir, &["add", "--", "old.txt"]);
        g(dir, &["commit", "-qm", "original"]);
        g(dir, &["mv", "old.txt", "middle.txt"]);
        g(dir, &["commit", "-qm", "rename"]);
        g(dir, &["mv", "middle.txt", "staged-name.txt"]);
        std::fs::rename(dir.join("staged-name.txt"), dir.join("new.txt")).unwrap();
        std::fs::write(dir.join("new.txt"), "existing line\nnew line\n").unwrap();

        let history = file_history(path, "staged-name.txt", "", 10).unwrap();
        assert_eq!(
            history
                .iter()
                .map(|commit| commit.file.as_str())
                .collect::<Vec<_>>(),
            ["middle.txt", "old.txt"]
        );
        let blame = blame_at(path, "new.txt", "", Some("staged-name.txt")).unwrap();
        assert_eq!(blame[0].author, "Ann");
        assert_eq!(blame[1].sha, "00000000");
        assert_eq!(blame[1].content, "new line");
        let historical = blame_at(path, &history[1].file, &history[1].sha, None).unwrap();
        assert_eq!(historical[0].content, "existing line");
        assert_eq!(
            file_history(path, &history[1].file, &history[1].sha, 10)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn blame_and_history_on_a_real_repo() {
        let dir = std::env::temp_dir().join(format!("gitmage-hist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_str().unwrap();
        g(&dir, &["init", "-q"]);
        g(&dir, &["config", "user.email", "a@a"]);
        g(&dir, &["config", "user.name", "Ann"]);
        std::fs::write(dir.join("f.txt"), "one\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "first"]);
        std::fs::write(dir.join("f.txt"), "one\ntwo\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "second"]);

        let hist = file_history(p, "f.txt", "", 10).unwrap();
        assert_eq!(hist.len(), 2);
        assert_eq!(hist[0].summary, "second");
        assert_eq!(hist[1].summary, "first");

        let bl = blame_at(p, "f.txt", "", None).unwrap();
        assert_eq!(bl.len(), 2);
        assert_eq!(bl[0].content, "one");
        assert_eq!(bl[1].content, "two");
        assert_eq!(bl[0].author, "Ann");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
