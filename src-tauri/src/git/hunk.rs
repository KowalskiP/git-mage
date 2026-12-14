//! Hunk-level staging (SPEC §6.3): split a file's diff into hunks and stage /
//! unstage individual hunks via `git apply --cached [--reverse]`.

use std::io::Write;
use std::path::{Component, Path};
use std::process::{Command, Stdio};
use crate::git::cmd::repo_git_command;

use crate::error::{AppError, AppResult};
use crate::model::Hunk;

/// Hunks of a file's diff. `staged=false` → worktree-vs-index (stageable);
/// `staged=true` → index-vs-HEAD (unstageable). Untracked files yield none.
pub fn file_hunks(path: &str, file: &str, staged: bool) -> AppResult<Vec<Hunk>> {
    // Keep hunk patches applicable even when the user's CLI diff uses
    // different prefixes, omits context, or changes the line indicators.
    let mut args = vec![
        "-c", "core.quotePath=false", "-c", "diff.suppressBlankEmpty=false",
        "--literal-pathspecs", "diff", "--no-color", "--no-ext-diff", "--no-textconv",
        "--src-prefix=a/", "--dst-prefix=b/", "--no-relative", "--unified=3",
        "--output-indicator-new=+", "--output-indicator-old=-", "--output-indicator-context= ",
    ];
    if staged {
        args.push("--cached");
    }
    args.push("--");
    args.push(file);

    let out = repo_git_command(path)
        .args(&args)
        .output()
        .map_err(|e| AppError::Git(format!("git diff: {e}")))?;
    if !out.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    let mut hunks = parse_hunks(&String::from_utf8_lossy(&out.stdout));
    if !hunks.is_empty() {
        let attr = repo_git_command(path).args(["check-attr", "-z", "filter", "--", file]).output()?;
        if !attr.status.success() {
            return Err(AppError::Git(String::from_utf8_lossy(&attr.stderr).trim().into()));
        }
        if attr.stdout.ends_with(b"\0filter\0lfs\0") {
            for hunk in &mut hunks {
                hunk.lfs_pointer = true;
            }
        }
    }
    Ok(hunks)
}

fn parse_hunks(diff: &str) -> Vec<Hunk> {
    let lines: Vec<&str> = diff.split_terminator('\n').collect();
    let Some(first) = lines.iter().position(|l| l.starts_with("@@")) else {
        return vec![];
    };
    let header = lines[..first].join("\n");

    let mut hunks = Vec::new();
    let mut i = first;
    while i < lines.len() {
        if !lines[i].starts_with("@@") {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        while i < lines.len() && !lines[i].starts_with("@@") {
            i += 1;
        }
        let body = &lines[start..i];
        hunks.push(Hunk {
            header: lines[start].to_string(),
            lines: lines[start + 1..i].iter().map(|s| s.to_string()).collect(),
            // file header + this hunk, newline-terminated so `git apply` is happy
            patch: format!("{}\n{}\n", header, body.join("\n")),
            lfs_pointer: false,
        });
    }
    hunks
}

/// Apply one hunk patch to the index. `reverse=true` unstages it.
pub fn apply_hunk(path: &str, patch: &str, reverse: bool) -> AppResult<()> {
    apply_cached(repo_git_command(path), patch, reverse)
}

fn apply_cached(mut command: Command, patch: &str, reverse: bool) -> AppResult<()> {
    let mut args = vec!["apply", "--cached"];
    if reverse {
        args.push("--reverse");
    }
    args.push("-");

    let mut child = command
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AppError::Git(format!("git apply: {e}")))?;

    {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| AppError::Git("no stdin for git apply".into()))?;
        stdin
            .write_all(patch.as_bytes())
            .map_err(|e| AppError::Git(format!("write patch: {e}")))?;
    } // stdin dropped (closed) here

    let out = child
        .wait_with_output()
        .map_err(|e| AppError::Git(format!("git apply: {e}")))?;
    if !out.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(())
}

fn selected_patch(hunk: &Hunk, selected: &[usize]) -> AppResult<String> {
    let invalid = || AppError::Git("Select one or more changed lines from the hunk".into());
    let changed = |line: &str| line.starts_with(['+', '-']);
    let selected: std::collections::HashSet<_> = selected.iter().copied().collect();
    if selected.is_empty() || selected.iter().any(|&index| {
        !hunk.lines.get(index).is_some_and(|line| changed(line))
    }) {
        return Err(invalid());
    }
    if hunk.lines.iter().filter(|line| changed(line)).count() == selected.len() {
        return Ok(hunk.patch.clone());
    }
    let right_range = hunk.header.split_whitespace().nth(2)
        .and_then(|range| range.strip_prefix('+')).ok_or_else(invalid)?;
    let (start, count) = right_range.split_once(',').unwrap_or((right_range, "1"));
    let start = start.parse::<usize>().map_err(|_| invalid())?;
    let count = count.parse::<usize>().map_err(|_| invalid())?;
    let last_previous = hunk.lines.iter().enumerate().rfind(|(index, line)| {
        match line.as_bytes().first() {
            Some(b' ') => true,
            Some(b'-') => selected.contains(index),
            Some(b'+') => !selected.contains(index),
            _ => false,
        }
    }).map(|(index, _)| index);
    let mut body = Vec::new();
    let mut kept = false;
    let mut previous_count = 0;
    for (index, line) in hunk.lines.iter().enumerate() {
        match line.as_bytes().first() {
            Some(b'-') if !selected.contains(&index) => kept = false,
            Some(b'+') if !selected.contains(&index) => {
                body.push(format!(" {}", &line[1..]));
                previous_count += 1;
                kept = true;
            }
            Some(b' ' | b'-' | b'+') => {
                body.push(line.clone());
                previous_count += usize::from(!line.starts_with('+'));
                kept = true;
            }
            Some(b'\\') if kept => {
                let restores_interior_line = hunk.lines.get(index.saturating_sub(1))
                    .is_some_and(|previous| previous.starts_with('-'))
                    && last_previous.is_some_and(|last| last > index);
                if restores_interior_line {
                    // The restored line used to end the file. It now needs a
                    // separator before the retained lines from the worktree.
                    if hunk.lines.iter().any(|entry| entry.ends_with('\r')) {
                        if let Some(previous) = body.last_mut() {
                            previous.push('\r');
                        }
                    }
                } else {
                    body.push(line.clone());
                }
            }
            _ => {}
        }
    }
    let previous_start = match (previous_count, count) {
        (0, 0) => start,
        (0, _) => start.saturating_sub(1),
        (_, 0) => start + 1,
        _ => start,
    };
    let (file_header, _) = hunk.patch.split_once("\n@@").ok_or_else(invalid)?;
    Ok(format!("{file_header}\n@@ -{previous_start},{previous_count} +{start},{count} @@\n{}\n",
        body.join("\n")))
}

/// Undo an unstaged hunk in Git's canonical representation, then materialize
/// the result with normal checkout conversions while leaving the index intact.
pub fn discard_hunk(path: &str, file: &str, patch: &str, lines: Option<&[usize]>) -> AppResult<()> {
    fn run(mut command: Command, args: &[&str]) -> AppResult<String> {
        let out = command.args(args).output()?;
        if !out.status.success() {
            return Err(AppError::Git(String::from_utf8_lossy(&out.stderr).trim().into()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim_end_matches(['\r', '\n']).into())
    }

    let relative = Path::new(file);
    if file.is_empty() || relative.components().any(|part| !matches!(part, Component::Normal(_))) {
        return Err(AppError::Git("Expected a repository-relative file path".into()));
    }
    let root = Path::new(path).canonicalize()?;
    let target = root.join(relative);
    let parent = target.parent().expect("nonempty relative path").canonicalize()?;
    if !parent.starts_with(&root) || target.parent() != Some(parent.as_path()) {
        return Err(AppError::Git("The file is outside the worktree or has a symlink parent".into()));
    }
    let metadata = match std::fs::symlink_metadata(&target) {
        Ok(metadata) if metadata.is_file() => Some(metadata),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        _ => return Err(AppError::Git("Only regular tracked files can be reverted by hunk".into())),
    };
    let read_entry = || run(repo_git_command(path), &["--literal-pathspecs", "ls-files", "--stage", "--", file]);
    let entry = read_entry()?;
    let mode = entry.split_whitespace().next().unwrap_or("");
    if !matches!(mode, "100644" | "100755") || entry.split_whitespace().nth(2) != Some("0") {
        return Err(AppError::Git("Expected a regular file in the index".into()));
    }

    let fingerprint = || -> AppResult<Option<String>> {
        match std::fs::symlink_metadata(&target) {
            Ok(meta) if meta.is_file() => run(
                repo_git_command(path), &["hash-object", "--no-filters", "--", file]
            ).map(Some),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            _ => Err(AppError::Git("The working file changed during discard".into())),
        }
    };
    let before = fingerprint()?;
    let hunks = file_hunks(path, file, false)?;
    let hunk = hunks.iter().find(|hunk| hunk.patch == patch)
        .ok_or_else(|| AppError::Git("The hunk changed. Reload the diff and try again".into()))?;
    let selected;
    let patch = if let Some(lines) = lines {
        selected = selected_patch(hunk, lines)?;
        selected.as_str()
    } else {
        patch
    };

    let temp = tempfile::tempdir()?;
    let index = temp.path().join("index");
    let temp_git = || {
        let mut command = repo_git_command(path);
        command.env("GIT_INDEX_FILE", &index);
        command.env("GIT_TERMINAL_PROMPT", "0");
        command
    };
    run(temp_git(), &["read-tree", "--empty"])?;
    if hunk.lfs_pointer {
        // The digest and byte count describe one object. Restore the complete
        // indexed pointer before checkout filters materialize its contents.
        let blob = entry.split_whitespace().nth(1).expect("A regular stage-zero index entry has an object ID");
        run(temp_git(), &["update-index", "--add", "--cacheinfo", &format!("{mode},{blob},{file}")])?;
    } else {
        if before.is_some() {
            let blob = run(repo_git_command(path), &["hash-object", "-w", &format!("--path={file}"), "--", file])?;
            run(temp_git(), &["update-index", "--add", "--cacheinfo", &format!("{mode},{blob},{file}")])?;
        }
        let mut apply = temp_git();
        apply.args(["-c", "apply.whitespace=nowarn", "-c", "apply.ignoreWhitespace=no"]);
        apply_cached(apply, patch, true)?;
    }
    let checkout = temp.path().join("checkout");
    std::fs::create_dir(&checkout)?;
    run(temp_git(), &["checkout-index", &format!("--prefix={}/", checkout.display()), "--", file])?;
    let materialized = checkout.join(relative);
    if !std::fs::symlink_metadata(&materialized)?.is_file() {
        return Err(AppError::Git("Reverting the hunk did not produce a regular file".into()));
    }

    let mut destination = tempfile::NamedTempFile::new_in(&parent)?;
    std::io::copy(&mut std::fs::File::open(&materialized)?, destination.as_file_mut())?;
    let permissions = metadata.map(|meta| meta.permissions())
        .unwrap_or(std::fs::metadata(&materialized)?.permissions());
    destination.as_file().set_permissions(permissions)?;
    if fingerprint()? != before {
        return Err(AppError::Git("The working file changed during discard".into()));
    }
    if read_entry()? != entry {
        return Err(AppError::Git("The index entry changed during discard".into()));
    }
    destination.persist(target).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unstaged_diff_and_staging_preserve_crlf_blobs() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().to_str().unwrap();
        let git = |args: &[&str]| {
            let out = repo_git_command(path).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            out.stdout
        };
        git(&["init"]);
        git(&["config", "core.autocrlf", "false"]);
        let file = fixture.path().join("windows.txt");
        std::fs::write(&file, b"one\r\ntwo\r\nthree\r\n").unwrap();
        git(&["add", "windows.txt"]);
        std::fs::write(&file, b"one\r\nchanged\r\nthree\r\n").unwrap();

        let hunks = file_hunks(path, "windows.txt", false).unwrap();
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].lines, [" one\r", "-two\r", "+changed\r", " three\r"]);
        apply_hunk(path, &hunks[0].patch, false).unwrap();
        assert!(file_hunks(path, "windows.txt", false).unwrap().is_empty());
        assert_eq!(git(&["show", ":windows.txt"]), b"one\r\nchanged\r\nthree\r\n");
    }

    #[test]
    fn discard_at_eof_preserves_encoding_other_hunks_and_index() {
        let fixture = tempfile::tempdir().unwrap();
        let directory = fixture.path();
        let path = directory.to_str().unwrap();
        let git = |args: &[&str]| {
            let out = repo_git_command(path).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            out.stdout
        };
        let write_encoded = |text: &str| {
            let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            std::fs::write(directory.join("file.txt"), bytes).unwrap();
        };
        git(&["init"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "diff.noprefix", "true"]);
        git(&["config", "diff.context", "0"]);
        git(&["config", "apply.whitespace", "fix"]);
        std::fs::write(directory.join(".gitattributes"), "file.txt text working-tree-encoding=UTF-16LE eol=crlf\n").unwrap();
        let middle = "context\r\n".repeat(12);
        write_encoded(&format!("first\r\n{middle}last \r\n"));
        git(&["add", "."]);
        git(&["commit", "-m", "base"]);
        write_encoded(&format!("staged\r\n{middle}last \r\n"));
        git(&["add", "file.txt"]);
        let staged = git(&["show", ":file.txt"]);

        write_encoded(&format!("keep\r\n{middle}last changed\r\nadded at EOF"));
        let hunks = file_hunks(path, "file.txt", false).unwrap();
        assert_eq!(hunks.len(), 2);
        discard_hunk(path, "file.txt", &hunks[1].patch, None).unwrap();

        let expected: Vec<u8> = format!("keep\r\n{middle}last \r\n")
            .encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(std::fs::read(directory.join("file.txt")).unwrap(), expected);
        assert_eq!(git(&["show", ":file.txt"]), staged);
        assert!(discard_hunk(path, "file.txt", &hunks[1].patch, None).is_err());

        write_encoded(&format!("keep\r\nnew line\r\n{middle}last \r\n"));
        let hunks = file_hunks(path, "file.txt", false).unwrap();
        let selected = hunks[0].lines.iter()
            .position(|line| line.starts_with("+new line")).unwrap();
        discard_hunk(path, "file.txt", &hunks[0].patch, Some(&[selected])).unwrap();
        assert_eq!(std::fs::read(directory.join("file.txt")).unwrap(), expected);
        assert_eq!(git(&["show", ":file.txt"]), staged);
    }

    #[test]
    #[cfg(unix)]
    fn discarding_selected_lines_runs_checkout_filter_and_keeps_failed_writes_atomic() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().to_str().unwrap();
        let git = |args: &[&str]| {
            let output = repo_git_command(path).args(args).output().unwrap();
            assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
            output.stdout
        };
        git(&["init"]);
        git(&["config", "filter.wrapped.clean", "sed 's/^work: //'"]);
        git(&["config", "filter.wrapped.smudge", "sed 's/^/work: /'"]);
        git(&["config", "filter.wrapped.required", "true"]);
        let file = "filtered [1].txt";
        let working = fixture.path().join(file);
        std::fs::write(fixture.path().join(".gitattributes"), "*.txt filter=wrapped\n").unwrap();
        std::fs::write(&working, "work: base\nwork: end\n").unwrap();
        git(&["add", "--", ".gitattributes", file]);
        let indexed = git(&["show", &format!(":{file}")]);
        assert_eq!(indexed, b"base\nend\n");

        let modified = "work: base\nwork: keep this\nwork: discard this\nwork: end\n";
        std::fs::write(&working, modified).unwrap();
        let hunk = &file_hunks(path, file, false).unwrap()[0];
        let line = hunk.lines.iter().position(|line| line == "+discard this").unwrap();

        git(&["config", "filter.wrapped.smudge", "false"]);
        assert!(discard_hunk(path, file, &hunk.patch, Some(&[line])).is_err());
        assert_eq!(std::fs::read_to_string(&working).unwrap(), modified);
        assert_eq!(git(&["show", &format!(":{file}")]), indexed);

        git(&["config", "filter.wrapped.smudge", "sed 's/^/work: /'"]);
        discard_hunk(path, file, &hunk.patch, Some(&[line])).unwrap();
        assert_eq!(std::fs::read_to_string(&working).unwrap(), "work: base\nwork: keep this\nwork: end\n");
        assert_eq!(git(&["show", &format!(":{file}")]), indexed);
    }

    #[test]
    fn discarding_one_lfs_pointer_line_restores_a_complete_object() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().to_str().unwrap();
        if !repo_git_command(path).args(["lfs", "version"]).output().is_ok_and(|out| out.status.success()) {
            return;
        }
        let git = |args: &[&str]| {
            let output = repo_git_command(path).args(args).output().unwrap();
            assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
            output.stdout
        };
        git(&["init"]);
        git(&["lfs", "install", "--local"]);
        git(&["lfs", "track", "*.bin"]);
        let file = "asset [1].bin";
        let asset = fixture.path().join(file);
        let indexed = [0x17; 1600];
        std::fs::write(&asset, indexed).unwrap();
        git(&["add", "--", ".gitattributes", file]);
        let pointer = git(&["show", &format!(":{file}")]);
        std::fs::write(&asset, [0x31; 2200]).unwrap();

        let hunks = file_hunks(path, file, false).unwrap();
        assert_eq!(hunks.len(), 1);
        let hunk = &hunks[0];
        assert!(hunk.lfs_pointer);
        let size = hunk.lines.iter().position(|line| line == "+size 2200").unwrap();
        discard_hunk(path, file, &hunk.patch, Some(&[size])).unwrap();
        assert_eq!(std::fs::read(asset).unwrap(), indexed);
        assert_eq!(git(&["show", &format!(":{file}")]), pointer);
    }

    #[test]
    fn restoring_a_removed_unterminated_line_keeps_other_selected_hunk_content() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().to_str().unwrap();
        let git = |args: &[&str]| {
            let output = repo_git_command(path).args(args).output().unwrap();
            assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
            output.stdout
        };
        git(&["init"]);
        git(&["config", "core.autocrlf", "false"]);
        let file = fixture.path().join("eof.txt");
        for separator in ["\n", "\r\n"] {
            let indexed = format!("keep{separator}old ending");
            std::fs::write(&file, &indexed).unwrap();
            git(&["add", "--", "eof.txt"]);
            std::fs::write(&file, format!("keep{separator}new line{separator}new ending")).unwrap();

            let hunk = &file_hunks(path, "eof.txt", false).unwrap()[0];
            let removal = hunk.lines.iter().position(|line| line == "-old ending").unwrap();
            discard_hunk(path, "eof.txt", &hunk.patch, Some(&[removal])).unwrap();
            let expected = format!("keep{separator}old ending{separator}new line{separator}new ending");
            assert_eq!(std::fs::read(&file).unwrap(), expected.as_bytes());
            assert_eq!(git(&["show", ":eof.txt"]), indexed.as_bytes());
        }
    }
}
