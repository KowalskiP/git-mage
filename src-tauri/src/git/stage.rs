//! Working-directory mutations: staging and committing (SPEC §6.3).

use crate::git::cmd::repo_git_command;

use crate::error::{AppError, AppResult};

fn output(path: &str, args: &[&str]) -> AppResult<Vec<u8>> {
    let out = repo_git_command(path)
        .args(args)
        .output()
        .map_err(|e| AppError::Git(format!("git: {e}")))?;
    if !out.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(out.stdout)
}

fn run(path: &str, args: &[&str]) -> AppResult<()> {
    output(path, args).map(drop)
}

pub(super) fn run_with_pathspecs<'a>(
    path: &str,
    args: &[&str],
    pathspecs: impl IntoIterator<Item = &'a str>,
) -> AppResult<()> {
    use std::io::Write;
    use std::process::Stdio;

    // One Git operation keeps rename pairs together even when the selection
    // would exceed the process argument length limit.
    let mut payload = Vec::new();
    for spec in pathspecs {
        if spec.contains('\0') {
            return Err(AppError::Git("A selected path contains a NUL character".into()));
        }
        payload.extend_from_slice(spec.as_bytes());
        payload.push(0);
    }
    let mut child = repo_git_command(path)
        .args(args)
        .args(["--pathspec-from-file=-", "--pathspec-file-nul"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let written = child.stdin.take().expect("piped stdin").write_all(&payload);
    let result = child.wait_with_output()?;
    if !result.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&result.stderr).trim().to_owned()));
    }
    written?;
    Ok(())
}

pub fn stage(path: &str, files: &[String]) -> AppResult<()> {
    if files.is_empty() {
        return Ok(());
    }

    let root = std::path::Path::new(path);
    let directories: std::collections::BTreeSet<_> = files
        .iter()
        .filter(|file| std::fs::symlink_metadata(root.join(file)).is_ok_and(|entry| entry.is_dir()))
        .map(String::as_str)
        .collect();
    if directories.is_empty() {
        return run_with_pathspecs(path, &["--literal-pathspecs", "add"], files.iter().map(String::as_str));
    }

    let mut index_args = vec!["--literal-pathspecs", "ls-files", "--stage", "-z", "--"];
    index_args.extend(directories.iter().copied());
    let index = output(path, &index_args)?;
    let replaced: std::collections::HashSet<_> = index
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let tab = entry.iter().position(|byte| *byte == b'\t')?;
            if entry.starts_with(b"160000 ") {
                return None;
            }
            let name = std::str::from_utf8(&entry[tab + 1..]).ok()?;
            directories.get(name).copied()
        })
        .collect();

    let mut pathspecs = Vec::with_capacity(files.len() + replaced.len());
    for file in files {
        if replaced.contains(file.as_str()) {
            let prefix = format!("{file}/");
            if files.iter().any(|entry| entry.starts_with(&prefix)) {
                // Adding the requested descendants replaces the index file.
                // Passing the directory as well would also stage its siblings.
                continue;
            }
            pathspecs.push(format!(":(exclude,literal){prefix}"));
        }
        pathspecs.push(format!(":(literal){file}"));
    }
    run_with_pathspecs(path, &["add"], pathspecs.iter().map(String::as_str))
}

pub fn unstage(path: &str, files: &[String]) -> AppResult<()> {
    if files.is_empty() {
        return Ok(());
    }
    run_with_pathspecs(path, &["--literal-pathspecs", "reset", "-q"], files.iter().map(String::as_str))
}

pub fn stage_all(path: &str) -> AppResult<()> {
    run(path, &["add", "-A"])
}

pub fn unstage_all(path: &str) -> AppResult<()> {
    run(path, &["reset", "-q"])
}

pub fn commit(path: &str, message: &str, amend: bool) -> AppResult<()> {
    let msg = message.trim();
    if msg.is_empty() {
        if amend {
            // Amend with no new message keeps the existing one.
            return run(path, &["commit", "--amend", "--no-edit"]);
        }
        return Err(AppError::Msg("Commit message is empty".into()));
    }
    let mut args = vec!["commit", "-m", msg];
    if amend {
        args.insert(1, "--amend");
    }
    run(path, &args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stages_and_unstages_rename_pairs_larger_than_a_windows_command_line() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().to_str().unwrap();
        run(path, &["init"]).unwrap();
        run(path, &["config", "user.name", "Test User"]).unwrap();
        run(path, &["config", "user.email", "test@example.com"]).unwrap();
        let suffix = "long-name".repeat(12);
        let pairs: Vec<_> = (0..160).map(|id| (
            format!("old [{id}] {suffix}"),
            format!("new [{id}] {suffix}"),
        )).collect();
        for (number, (old, _)) in pairs.iter().enumerate() {
            std::fs::write(fixture.path().join(old), format!("unique content {number}")).unwrap();
        }
        stage_all(path).unwrap();
        commit(path, "Base", false).unwrap();
        for (old, new) in &pairs {
            std::fs::rename(fixture.path().join(old), fixture.path().join(new)).unwrap();
        }
        let paths: Vec<_> = pairs.iter().flat_map(|(old, new)| [old.clone(), new.clone()]).collect();
        assert!(paths.iter().map(|name| name.len() + 1).sum::<usize>() > 32_767);

        stage(path, &paths).unwrap();
        let staged = super::super::status(path).unwrap();
        assert_eq!(staged.staged.len(), pairs.len());
        assert!(staged.staged.iter().all(|entry| entry.status == "R"));
        unstage(path, &paths).unwrap();
        let restored = super::super::status(path).unwrap();
        assert!(restored.staged.is_empty());
        assert_eq!(restored.unstaged.len(), pairs.len());
    }

    #[test]
    fn stages_only_the_selected_paths_when_a_file_becomes_a_directory() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        let path = root.to_str().unwrap();
        let git = |args: &[&str]| output(path, args).unwrap();
        let parent = "node [1]";
        let child = "node [1]/child";
        git(&["init"]);
        git(&["config", "user.name", "Test User"]);
        git(&["config", "user.email", "test@example.com"]);
        std::fs::write(root.join(parent), "file").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "Base"]);
        std::fs::remove_file(root.join(parent)).unwrap();
        std::fs::create_dir(root.join(parent)).unwrap();
        std::fs::write(root.join(child), "child").unwrap();
        std::fs::write(root.join(parent).join("other"), "other").unwrap();
        std::fs::write(root.join("separate"), "separate").unwrap();

        let staged = || git(&["diff", "--cached", "--no-renames", "--name-status", "-z"]);
        stage(path, &[parent.into(), "separate".into()]).unwrap();
        assert_eq!(staged(), b"D\0node [1]\0A\0separate\0");
        unstage(path, &[parent.into()]).unwrap();
        assert_eq!(staged(), b"A\0separate\0");

        stage(path, &[parent.into(), child.into()]).unwrap();
        assert_eq!(staged(), b"D\0node [1]\0A\0node [1]/child\0A\0separate\0");
        unstage(path, &[parent.into()]).unwrap();
        assert_eq!(staged(), b"A\0separate\0");
        assert_eq!(std::fs::read_to_string(root.join(child)).unwrap(), "child");
        assert_eq!(
            std::fs::read_to_string(root.join(parent).join("other")).unwrap(),
            "other"
        );

        unstage(path, &[]).unwrap();
        assert_eq!(staged(), b"A\0separate\0");
    }
}
