use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Component, Path};

use crate::error::{AppError, AppResult};
use crate::git::cmd::repo_git_command;

fn ignore_pattern(file: &str) -> AppResult<String> {
    if file.is_empty()
        || file.contains(['\n', '\r', '\0'])
        || file == ".gitignore"
        || file.split('/').any(|part| {
            part.is_empty() || matches!(part, "." | "..") || part.eq_ignore_ascii_case(".git")
        })
        || Path::new(file)
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(AppError::Git(
            "Expected a file path relative to the repository".into(),
        ));
    }
    let mut pattern = String::from("/");
    for character in file.chars() {
        if matches!(character, '\\' | '*' | '?' | '[' | ']' | ' ') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    Ok(pattern)
}

fn replace_ignore(
    path: &Path,
    expected: Option<&[u8]>,
    replacement: Option<&[u8]>,
) -> AppResult<()> {
    let current = match std::fs::symlink_metadata(path) {
        Ok(info) if info.is_file() => Some((std::fs::read(path)?, info.permissions())),
        Ok(_) => {
            return Err(AppError::Git(
                "The repository .gitignore must be a regular file".into(),
            ))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    if current.as_ref().map(|(bytes, _)| bytes.as_slice()) != expected {
        return Err(AppError::Git(
            "The .gitignore file changed. Review it and try again".into(),
        ));
    }
    match replacement {
        Some(bytes) => {
            let directory = path
                .parent()
                .ok_or_else(|| AppError::Git("Missing repository directory".into()))?;
            let mut temp = tempfile::NamedTempFile::new_in(directory)?;
            temp.write_all(bytes)?;
            if let Some((_, permissions)) = current {
                temp.as_file().set_permissions(permissions)?;
                temp.persist(path).map_err(|error| error.error)?;
            } else {
                temp.persist_noclobber(path).map_err(|error| error.error)?;
            }
        }
        None if current.is_some() => std::fs::remove_file(path)?,
        None => {}
    }
    Ok(())
}

pub fn ignore_and_untrack(path: &str, files: &[String]) -> AppResult<()> {
    let selected: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    if selected.is_empty() {
        return Ok(());
    }

    let patterns = selected
        .iter()
        .map(|file| ignore_pattern(file))
        .collect::<AppResult<Vec<_>>>()?;
    let root = Path::new(path);
    for file in &selected {
        if std::fs::symlink_metadata(root.join(file)).is_ok_and(|metadata| metadata.is_dir()) {
            return Err(AppError::Git(
                "Select files rather than directories to stop tracking".into(),
            ));
        }
    }
    let tracked = repo_git_command(path)
        .args(["ls-files", "-z"])
        .output()?;
    if !tracked.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&tracked.stderr).trim().to_owned(),
        ));
    }
    let tracked: BTreeSet<_> = tracked.stdout
        .split(|byte| *byte == 0)
        .filter_map(|file| std::str::from_utf8(file).ok())
        .filter(|file| selected.contains(file))
        .collect();

    let remove = |dry_run: bool| -> AppResult<()> {
        if tracked.is_empty() {
            return Ok(());
        }
        let mut args = vec!["--literal-pathspecs", "rm", "--cached", "--ignore-unmatch"];
        if dry_run {
            args.push("--dry-run");
        }
        super::stage::run_with_pathspecs(path, &args, tracked.iter().copied())
    };
    remove(true)?;

    let ignore = root.join(".gitignore");
    let original = match std::fs::symlink_metadata(&ignore) {
        Ok(info) if info.is_file() => Some(std::fs::read(&ignore)?),
        Ok(_) => {
            return Err(AppError::Git(
                "The repository .gitignore must be a regular file".into(),
            ))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let mut rules = original.clone().unwrap_or_default();
    if !rules.is_empty() && !rules.ends_with(b"\n") {
        rules.push(b'\n');
    }
    for pattern in patterns {
        // Append again when an existing rule was subsequently negated.
        rules.extend_from_slice(pattern.as_bytes());
        rules.push(b'\n');
    }
    replace_ignore(&ignore, original.as_deref(), Some(&rules))?;

    let result = (|| {
        let mut check = repo_git_command(path)
            .args(["check-ignore", "--no-index", "-z", "--stdin"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;
        let mut input = Vec::new();
        for file in &selected {
            // A leading colon in the filename must not become pathspec magic.
            input.extend_from_slice(b"./");
            input.extend_from_slice(file.as_bytes());
            input.push(0);
        }
        // check-ignore streams results while reading paths. Drain stdout
        // concurrently so large selections cannot fill both pipes.
        let mut stdin = check.stdin.take().expect("piped stdin");
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let checked = check.wait_with_output();
        let written = writer.join().map_err(|_| AppError::Git("Could not write paths to Git".into()))?;
        let checked = checked?;
        if checked.status.code() != Some(1) && !checked.status.success() {
            return Err(AppError::Git(String::from_utf8_lossy(&checked.stderr).trim().to_owned()));
        }
        written?;
        if checked.stdout.split(|byte| *byte == 0).filter(|path| !path.is_empty()).count() != selected.len()
        {
            return Err(AppError::Git(
                "An existing ignore rule overrides one or more selected paths".into(),
            ));
        }
        remove(false)
    })();

    if let Err(error) = result {
        if let Err(rollback) = replace_ignore(&ignore, Some(&rules), original.as_deref()) {
            return Err(AppError::Git(format!(
                "{error}\nCould not restore .gitignore: {rollback}"
            )));
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(path: &str, args: &[&str]) -> String {
        let out = repo_git_command(path).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap();
        git(path, &["init", "-b", "main"]);
        git(path, &["config", "user.name", "Test"]);
        git(path, &["config", "user.email", "test@example.com"]);
        dir
    }

    #[cfg(unix)]
    #[test]
    fn ignores_mixed_files_with_backslashes_and_keeps_working_files() {
        let dir = fixture();
        let path = dir.path().to_str().unwrap();
        let tracked = "literal\\name[1].txt";
        let new = "new ? file.txt";
        let colon = ":(literal)another file";
        let unrelated = "literal/name1.txt";
        std::fs::create_dir(dir.path().join("literal")).unwrap();
        std::fs::write(dir.path().join(tracked), "tracked").unwrap();
        git(path, &["--literal-pathspecs", "add", "--", tracked]);
        git(path, &["commit", "-m", "root"]);
        std::fs::write(dir.path().join(new), "untracked").unwrap();
        std::fs::write(dir.path().join(unrelated), "unrelated").unwrap();
        std::fs::write(dir.path().join(colon), "untracked").unwrap();
        ignore_and_untrack(path, &[tracked.into(), new.into(), colon.into()]).unwrap();
        assert_eq!(git(path, &["ls-files"]), "");
        assert!(dir.path().join(tracked).is_file());
        assert!(dir.path().join(new).is_file());
        let status = git(path, &["status", "--short", "--untracked-files=all"]);
        assert!(status.contains(unrelated));
        assert!(!status.contains("new ? file.txt"));
        assert!(!status.contains(colon));
        assert!(
            git(path, &["check-ignore", "--no-index", "--", tracked, new])
                .contains("new ? file.txt")
        );
    }

    #[test]
    fn ignores_many_mixed_paths_without_exceeding_the_process_argument_limit() {
        let dir = fixture();
        let path = dir.path().to_str().unwrap();
        let suffix = "long-name".repeat(12);
        let files: Vec<_> = (0..340).map(|id| format!("file [{id}] {suffix}")).collect();
        for file in &files[..170] {
            std::fs::write(dir.path().join(file), "tracked").unwrap();
        }
        git(path, &["add", "--all"]);
        git(path, &["commit", "-m", "root"]);
        for file in &files[170..] {
            std::fs::write(dir.path().join(file), "untracked").unwrap();
        }
        assert!(files.iter().map(|file| file.len() + 1).sum::<usize>() > 32_767);

        ignore_and_untrack(path, &files).unwrap();
        assert_eq!(git(path, &["ls-files"]), "");
        assert_eq!(git(path, &["ls-files", "--others", "--exclude-standard"]), ".gitignore\n");
        assert!(files.iter().all(|file| dir.path().join(file).is_file()));
    }

    #[test]
    fn keeps_an_index_only_change_when_git_refuses_to_untrack() {
        let dir = fixture();
        let path = dir.path().to_str().unwrap();
        let file = dir.path().join("example");
        std::fs::write(&file, "original").unwrap();
        git(path, &["add", "--", "example"]);
        git(path, &["commit", "-m", "root"]);
        std::fs::write(&file, "staged edit").unwrap();
        git(path, &["add", "--", "example"]);
        std::fs::write(&file, "another edit").unwrap();
        assert!(ignore_and_untrack(path, &["example".to_owned()]).is_err());
        assert!(!dir.path().join(".gitignore").exists());
        assert_eq!(git(path, &["show", ":example"]), "staged edit");
        assert_eq!(std::fs::read_to_string(file).unwrap(), "another edit");
    }
}
