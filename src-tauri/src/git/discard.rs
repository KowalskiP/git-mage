use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::git::cmd::repo_git_command;

#[derive(Deserialize, Serialize)]
struct Receipt {
    head: String,
    head_ref: String,
    tree: String,
    paths: Vec<String>,
}

fn git(path: &str, args: &[&str]) -> AppResult<Vec<u8>> {
    let output = repo_git_command(path).args(args).output()?;
    if !output.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    Ok(output.stdout)
}

fn git_text(path: &str, args: &[&str]) -> AppResult<String> {
    Ok(String::from_utf8_lossy(&git(path, args)?)
        .trim_end_matches(['\r', '\n'])
        .to_owned())
}

fn receipt_path(path: &str) -> AppResult<PathBuf> {
    Ok(PathBuf::from(git_text(
        path,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "gitmage-staged-discard.json",
        ],
    )?))
}

fn snapshot_ref(tree: &str) -> String {
    format!("refs/gitmage/discarded-trees/{tree}")
}

fn read_selected_paths(path: &str, args: &[&str], files: &[String]) -> AppResult<Vec<u8>> {
    // Inspection commands lack stdin pathspec support. Batch only the reads;
    // the restore below still receives the whole selection in one operation.
    const PATH_ARGUMENT_BUDGET: usize = 24_000;
    let mut command = vec!["--literal-pathspecs"];
    command.extend_from_slice(args);
    command.push("--");
    let prefix = command.len();
    let mut bytes = 0;
    let mut output = Vec::new();
    for file in files {
        let cost = file.len() + 3;
        if bytes > 0 && bytes + cost > PATH_ARGUMENT_BUDGET {
            output.extend(git(path, &command)?);
            command.truncate(prefix);
            bytes = 0;
        }
        command.push(file);
        bytes += cost;
    }
    if bytes > 0 {
        output.extend(git(path, &command)?);
    }
    Ok(output)
}

fn restore_selected_paths(path: &str, source: &str, files: &[String]) -> AppResult<()> {
    super::stage::run_with_pathspecs(
        path,
        &["--literal-pathspecs", "restore", "--source", source, "--staged", "--worktree"],
        files.iter().map(String::as_str),
    )
}

fn selected_paths(files: &[String]) -> AppResult<Vec<String>> {
    let files: Vec<_> = files
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if files.is_empty()
        || files.iter().any(|file| {
            file.is_empty()
                || file.contains('\0')
                || file.split('/').any(|part| {
                    part.is_empty()
                        || matches!(part, "." | "..")
                        || part.eq_ignore_ascii_case(".git")
                })
                || Path::new(file)
                    .components()
                    .any(|part| !matches!(part, Component::Normal(_)))
        })
    {
        return Err(AppError::Git(
            "Select staged files relative to the repository".into(),
        ));
    }
    Ok(files)
}

fn require_clean_working_paths(path: &str, files: &[String]) -> AppResult<()> {
    let unstaged = read_selected_paths(path, &["diff", "--name-only", "--no-renames", "-z"], files)?;
    let untracked = read_selected_paths(path, &["ls-files", "--others", "-z"], files)?;
    if !unstaged.is_empty() || !untracked.is_empty() {
        return Err(AppError::Git("Selected paths contain unstaged changes. Resolve them before discarding or restoring staged changes".into()));
    }
    Ok(())
}

fn check_restore_paths(path: &str, target: &str) -> AppResult<()> {
    super::ops::require_idle_worktree(path)?;
    let untracked = git(path, &["ls-files", "--others", "-z"])?;
    let untracked: BTreeSet<_> = untracked
        .split(|byte| *byte == 0)
        .map(|name| name.strip_suffix(b"/").unwrap_or(name))
        .filter(|name| !name.is_empty())
        .collect();
    let tree = git(path, &["ls-tree", "-r", "-z", target])?;
    for entry in tree
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let tab = entry
            .iter()
            .position(|byte| *byte == b'\t')
            .ok_or_else(|| AppError::Git("Invalid tree entry".into()))?;
        let (info, name) = (&entry[..tab], &entry[tab + 1..]);
        let gitlink = info.starts_with(b"160000 commit ");
        let ancestor_is_untracked = name
            .iter()
            .enumerate()
            .any(|(index, byte)| *byte == b'/' && untracked.contains(&name[..index]));
        let descendant_is_untracked = if gitlink || untracked.is_empty() {
            false
        } else {
            let mut prefix = name.to_vec();
            prefix.push(b'/');
            untracked
                .range(prefix.as_slice()..)
                .next()
                .is_some_and(|entry| entry.starts_with(&prefix))
        };
        if untracked.contains(name) || ancestor_is_untracked || descendant_is_untracked {
            return Err(AppError::Git(format!(
                "Discard would overwrite untracked files at '{}'",
                String::from_utf8_lossy(name),
            )));
        }
        if gitlink {
            let name = std::str::from_utf8(name).map_err(|error| {
                AppError::Git(format!("Could not read submodule path: {error}"))
            })?;
            let child = Path::new(path).join(name);
            if child.join(".git").exists() {
                let child = child
                    .to_str()
                    .ok_or_else(|| AppError::Git("Invalid submodule path".into()))?;
                let oid =
                    std::str::from_utf8(&info[b"160000 commit ".len()..]).map_err(|error| {
                        AppError::Git(format!("Could not read submodule commit: {error}"))
                    })?;
                check_restore_paths(child, oid)?;
            }
        }
    }
    Ok(())
}

pub fn discard_all(path: &str) -> AppResult<()> {
    let head = git_text(path, &["rev-parse", "--verify", "HEAD"])?;
    check_restore_paths(path, &head)?;
    if git_text(path, &["rev-parse", "--verify", "HEAD"])? != head {
        return Err(AppError::Git(
            "HEAD changed. Review the working tree and try again".into(),
        ));
    }
    // Restore files and gitlinks without moving HEAD or adding a reflog entry.
    git(
        path,
        &[
            "restore",
            "--source",
            &head,
            "--staged",
            "--worktree",
            "--recurse-submodules",
            "--",
            ":/",
        ],
    )?;
    Ok(())
}

pub fn discard_staged(path: &str, files: &[String]) -> AppResult<()> {
    let paths = selected_paths(files)?;
    let head = git_text(path, &["rev-parse", "--verify", "HEAD"])?;
    let head_ref = git_text(path, &["rev-parse", "--symbolic-full-name", "HEAD"])?;
    let tree = git_text(path, &["write-tree"])?;
    let changed = read_selected_paths(
        path,
        &[
            "diff",
            "--cached",
            "--name-only",
            "--no-renames",
            "-z",
            &head,
        ],
        &paths,
    )?;
    let actual: BTreeSet<_> = changed
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .collect();
    let expected: BTreeSet<_> = paths.iter().map(|name| name.as_bytes()).collect();
    if actual != expected {
        return Err(AppError::Git(
            "The selection no longer matches the staged files".into(),
        ));
    }
    require_clean_working_paths(path, &paths)?;
    if git_text(path, &["write-tree"])? != tree
        || git_text(path, &["rev-parse", "--verify", "HEAD"])? != head
        || git_text(path, &["rev-parse", "--symbolic-full-name", "HEAD"])? != head_ref
    {
        return Err(AppError::Git(
            "HEAD or the index changed. Review the selection before discarding it".into(),
        ));
    }

    let receipt_file = receipt_path(path)?;
    let mut staged_receipt = tempfile::NamedTempFile::new_in(
        receipt_file
            .parent()
            .ok_or_else(|| AppError::Git("Missing Git directory for discard recovery".into()))?,
    )?;
    let receipt = Receipt {
        head,
        head_ref,
        tree,
        paths,
    };
    serde_json::to_writer(&mut staged_receipt, &receipt)
        .map_err(|error| AppError::Msg(format!("Could not record staged discard: {error}")))?;
    staged_receipt.flush()?;
    git(
        path,
        &["update-ref", &snapshot_ref(&receipt.tree), &receipt.tree],
    )?;
    // Save recovery information before changing the index or worktree.
    staged_receipt
        .persist(receipt_file)
        .map_err(|error| error.error)?;
    restore_selected_paths(path, &receipt.head, &receipt.paths)?;
    Ok(())
}

pub fn has_staged_discard(path: &str) -> AppResult<bool> {
    Ok(receipt_path(path)?.is_file())
}

pub fn undo_staged_discard(path: &str) -> AppResult<()> {
    let file = receipt_path(path)?;
    let receipt: Receipt = serde_json::from_slice(&std::fs::read(&file)?)
        .map_err(|error| AppError::Msg(format!("Could not read staged discard: {error}")))?;
    let paths = selected_paths(&receipt.paths)?;
    if git_text(path, &["rev-parse", "--verify", "HEAD"])? != receipt.head
        || git_text(path, &["rev-parse", "--symbolic-full-name", "HEAD"])? != receipt.head_ref
    {
        return Err(AppError::Git(
            "HEAD changed since the staged discard".into(),
        ));
    }
    if git_text(
        path,
        &["rev-parse", "--verify", &snapshot_ref(&receipt.tree)],
    )? != receipt.tree
    {
        return Err(AppError::Git(
            "The staged discard snapshot is missing".into(),
        ));
    }
    let staged = read_selected_paths(
        path,
        &[
            "diff",
            "--cached",
            "--name-only",
            "--no-renames",
            "-z",
            &receipt.head,
        ],
        &paths,
    )?;
    if !staged.is_empty() {
        return Err(AppError::Git(
            "The discarded paths have new staged changes".into(),
        ));
    }
    require_clean_working_paths(path, &paths)?;
    restore_selected_paths(path, &receipt.tree, &paths)?;
    std::fs::remove_file(file)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discard_all_restores_submodules_without_touching_head_history() {
        let temp = tempfile::tempdir().unwrap();
        let init = |name| {
            let directory = temp.path().join(name);
            std::fs::create_dir(&directory).unwrap();
            let path = directory.to_str().unwrap();
            for arguments in [
                &["init"][..],
                &["config", "user.name", "Test User"],
                &["config", "user.email", "test@example.com"],
            ] {
                git(path, arguments).unwrap();
            }
            directory
        };
        let source = init("sub-source");
        let source_path = source.to_str().unwrap();
        std::fs::write(source.join("sub.txt"), "base").unwrap();
        git(source_path, &["add", "."]).unwrap();
        git(source_path, &["commit", "-m", "Submodule base"]).unwrap();
        let pinned = git_text(source_path, &["rev-parse", "HEAD"]).unwrap();
        let root = init("root");
        let path = root.to_str().unwrap();
        git(
            path,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                source_path,
                "sub dir",
            ],
        )
        .unwrap();
        std::fs::write(root.join("tracked"), "base").unwrap();
        git(path, &["add", "."]).unwrap();
        git(path, &["commit", "-m", "Base"]).unwrap();
        git(path, &["checkout", "--detach"]).unwrap();
        git(path, &["reset", "--soft", "HEAD"]).unwrap();
        git(path, &["config", "core.logAllRefUpdates", "false"]).unwrap();
        let reflog = git(path, &["reflog", "--format=%H%x09%gs"]).unwrap();

        let child = root.join("sub dir");
        let child_path = child.to_str().unwrap();
        git(
            child_path,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "--allow-empty",
                "-m",
                "Local",
            ],
        )
        .unwrap();
        std::fs::write(child.join("sub.txt"), "dirty").unwrap();
        std::fs::write(child.join("untracked"), "keep").unwrap();
        std::fs::write(root.join("tracked"), "staged").unwrap();
        git(path, &["add", "tracked"]).unwrap();
        std::fs::write(root.join("tracked"), "unstaged").unwrap();

        discard_all(path).unwrap();
        assert_eq!(
            git_text(child_path, &["rev-parse", "HEAD"]).unwrap(),
            pinned
        );
        assert_eq!(
            std::fs::read_to_string(child.join("sub.txt")).unwrap(),
            "base"
        );
        assert_eq!(
            std::fs::read_to_string(child.join("untracked")).unwrap(),
            "keep"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("tracked")).unwrap(),
            "base"
        );
        assert!(git(path, &["diff", "--cached"]).unwrap().is_empty());
        assert_eq!(
            git(path, &["reflog", "--format=%H%x09%gs"]).unwrap(),
            reflog
        );

        git(path, &["rm", "tracked"]).unwrap();
        std::fs::write(root.join("tracked"), "now untracked").unwrap();
        assert!(discard_all(path).is_err());
        assert_eq!(
            std::fs::read_to_string(root.join("tracked")).unwrap(),
            "now untracked"
        );
    }

    #[test]
    fn undo_restores_large_selections_without_resetting_other_staged_paths() {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path();
        let path = root.to_str().unwrap();
        let run = |args: &[&str]| git_text(path, args).unwrap();
        run(&["init"]);
        run(&["config", "user.name", "Test User"]);
        run(&["config", "user.email", "test@example.com"]);
        let suffix = "long-name".repeat(12);
        let files: Vec<_> = (0..300).map(|id| format!("file [{id}] {suffix}")).collect();
        assert!(files.iter().map(|name| name.len() + 1).sum::<usize>() > 32_767);
        for file in &files {
            std::fs::write(root.join(file), "original").unwrap();
        }
        std::fs::write(root.join("other"), "original").unwrap();
        run(&["add", "--all"]);
        run(&["commit", "-m", "Base"]);
        for file in &files {
            std::fs::write(root.join(file), "recover me").unwrap();
        }
        run(&["add", "--all"]);
        discard_staged(path, &files).unwrap();
        assert!(run(&["diff", "--cached", "--name-only"]).is_empty());

        std::fs::write(root.join("other"), "new staged work").unwrap();
        run(&["add", "--", "other"]);
        undo_staged_discard(path).unwrap();
        assert_eq!(run(&["show", ":other"]), "new staged work");
        assert_eq!(run(&["diff", "--cached", "--name-only"]).lines().count(), files.len() + 1);
        assert!(files.iter().all(|file| std::fs::read_to_string(root.join(file)).unwrap() == "recover me"));
    }

    #[test]
    fn undo_preserves_other_staged_and_unstaged_changes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().to_str().unwrap();
        let run = |args: &[&str]| git_text(path, args).unwrap();
        let write = |name, content| std::fs::write(temp.path().join(name), content).unwrap();
        run(&["init"]);
        run(&["config", "user.name", "Test User"]);
        run(&["config", "user.email", "test@example.com"]);
        write("selected", "base");
        write("other", "base");
        run(&["add", "."]);
        run(&["commit", "-m", "Base"]);

        write("selected", "discarded");
        write("other", "already staged");
        run(&["add", "."]);
        let selection = ["selected".to_owned()];
        discard_staged(path, &selection).unwrap();
        assert_eq!(run(&["show", ":selected"]), "base");
        assert_eq!(run(&["show", ":other"]), "already staged");

        write("other", "new staged content");
        run(&["add", "other"]);
        write("other", "unstaged content");
        write("selected", "new local edit");
        assert!(undo_staged_discard(path).is_err());
        assert_eq!(
            std::fs::read_to_string(temp.path().join("selected")).unwrap(),
            "new local edit"
        );
        write("selected", "base");
        undo_staged_discard(path).unwrap();
        assert_eq!(run(&["show", ":selected"]), "discarded");
        assert_eq!(run(&["show", ":other"]), "new staged content");
        assert_eq!(
            std::fs::read_to_string(temp.path().join("other")).unwrap(),
            "unstaged content"
        );
        assert!(!has_staged_discard(path).unwrap());
    }
}
