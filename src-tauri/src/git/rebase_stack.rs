use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::git::cmd::repo_git_command;
use super::ops::NetworkCredentials;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StackBranchUpdate {
    pub branch: String,
    pub before: String,
    pub after: String,
    #[serde(default)]
    pub remote_head: Option<String>,
}

fn git(path: &str, args: &[&str]) -> AppResult<String> {
    let output = repo_git_command(path)
        .env("GIT_EDITOR", "true")
        .args(args)
        .output()?;
    if !output.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&output.stderr).trim().into()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim_end().into())
}

fn replay_git(path: &str, feature_finish: bool, args: &[&str]) -> AppResult<String> {
    if feature_finish {
        let mut command = vec!["-c", "submodule.recurse=false"];
        command.extend_from_slice(args);
        git(path, &command)
    } else {
        git(path, args)
    }
}

fn branch_ref(path: &str, branch: &str) -> AppResult<String> {
    let reference = format!("refs/heads/{branch}");
    git(path, &["check-ref-format", &reference])?;
    Ok(reference)
}

fn tip(path: &str, reference: &str) -> AppResult<String> {
    git(path, &["rev-parse", "--verify", "--end-of-options", &format!("{reference}^{{commit}}")])
}

fn check_worktrees(path: &str, refs: &[String]) -> AppResult<()> {
    let current = std::fs::canonicalize(path)?;
    for worktree in super::worktree::worktree_entries(path)? {
        if let Some(branch) = worktree.branch.or_else(|| super::worktree::reserved_branch(&worktree.path)) {
            if refs.contains(&format!("refs/heads/{branch}"))
                && std::fs::canonicalize(&worktree.path).ok().as_ref() != Some(&current)
            {
                return Err(AppError::Git(format!(
                    "Branch '{branch}' is checked out at '{}'", worktree.path
                )));
            }
        }
    }
    Ok(())
}

fn ensure_idle(path: &str) -> AppResult<()> {
    for name in ["rebase-merge", "rebase-apply", "sequencer", "MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD"] {
        let marker = git(path, &["rev-parse", "--git-path", name])?;
        if Path::new(path).join(marker).exists() {
            return Err(AppError::Git("Finish the Git operation in progress first".into()));
        }
    }
    Ok(())
}

fn ensure_clean(path: &str) -> AppResult<()> {
    if !git(path, &["status", "--porcelain", "--untracked-files=all", "--ignore-submodules=none"])?.is_empty() {
        return Err(AppError::Git("Stack rebase requires a clean working tree".into()));
    }
    Ok(())
}

fn ensure_ready(path: &str, preserve_submodules: bool) -> AppResult<()> {
    ensure_idle(path)?;
    if !preserve_submodules {
        return ensure_clean(path);
    }
    let status = git(path, &["status", "--porcelain", "--untracked-files=all", "--ignore-submodules=all"])?;
    let staged = git(path, &["diff", "--cached", "--name-only", "--ignore-submodules=none", "--"])?;
    if !status.is_empty() || !staged.is_empty() {
        return Err(AppError::Git("GitFlow rebase requires a clean superproject index and working tree".into()));
    }
    Ok(())
}

fn update_refs(path: &str, updates: &[StackBranchUpdate], message: &str) -> AppResult<()> {
    let mut child = repo_git_command(path)
        .args(["update-ref", "-m", message, "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut input) = child.stdin.take() {
        writeln!(input, "start")?;
        for update in updates {
            writeln!(
                input, "update refs/heads/{} {} {}",
                update.branch, update.after, update.before
            )?;
        }
        writeln!(input, "prepare\ncommit")?;
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&output.stderr).trim().into()));
    }
    Ok(())
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StackReceipt {
    pulls: Vec<i64>,
    #[serde(default)]
    repository: Option<String>,
    pub updates: Vec<StackBranchUpdate>,
    pub published: bool,
}

fn metadata_path(path: &str, file: &str) -> AppResult<std::path::PathBuf> {
    let relative = git(path, &["rev-parse", "--git-path", file])?;
    Ok(Path::new(path).join(relative))
}

fn receipt_path(path: &str) -> AppResult<std::path::PathBuf> {
    metadata_path(path, "gitmage-stack-receipt.json")
}

pub fn stack_receipt(path: &str, pull: i64) -> AppResult<Option<StackReceipt>> {
    let bytes = match std::fs::read(receipt_path(path)?) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    let receipt: StackReceipt = serde_json::from_slice(&bytes)
        .map_err(|error| AppError::Git(format!("Could not read the stack receipt: {error}")))?;
    Ok((receipt.pulls.contains(&pull) && receipt.repository == repository_identity(path))
        .then_some(receipt))
}

fn repository_identity(path: &str) -> Option<String> {
    let remote = crate::forge::require_ref(path).ok()?;
    Some(format!("{}/{}", remote.host, remote.full_path()).to_ascii_lowercase())
}

fn prepare_receipt(path: &str, receipt: &StackReceipt) -> AppResult<(tempfile::NamedTempFile, std::path::PathBuf)> {
    let file = receipt_path(path)?;
    let parent = file.parent().ok_or_else(|| AppError::Git("Missing Git directory".into()))?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(temp.as_file_mut(), receipt)
        .map_err(|error| AppError::Git(format!("Could not save the stack receipt: {error}")))?;
    Ok((temp, file))
}

pub fn undo_stack_receipt(path: &str, pull: i64) -> AppResult<()> {
    let receipt = stack_receipt(path, pull)?
        .ok_or_else(|| AppError::Git("No stack rebase to undo for this pull request".into()))?;
    undo_stack_rebase(path, &receipt.updates)?;
    std::fs::remove_file(receipt_path(path)?)?;
    Ok(())
}

pub fn push_stack_receipt(path: &str, pull: i64, credentials: &NetworkCredentials) -> AppResult<()> {
    let mut receipt = stack_receipt(path, pull)?
        .ok_or_else(|| AppError::Git("No stack rebase to publish for this pull request".into()))?;
    if receipt.published {
        return Err(AppError::Git("The stack was already published".into()));
    }
    receipt.published = true;
    let (temp, file) = prepare_receipt(path, &receipt)?;
    push_stack(path, &receipt.updates, credentials)?;
    temp.persist(file).map_err(|error| error.error)?;
    Ok(())
}

#[derive(Deserialize, Serialize)]
struct PendingStack {
    #[serde(default = "pending_format_version")]
    format_version: u32,
    #[serde(default)]
    pulls: Vec<i64>,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    feature_finish: Option<String>,
    #[serde(default)]
    preserve_submodules: Vec<String>,
    original: String,
    original_ref: Option<String>,
    base: String,
    branches: Vec<PendingBranch>,
    updates: Vec<StackBranchUpdate>,
}

fn pending_format_version() -> u32 {
    1
}

#[derive(Deserialize, Serialize)]
struct PendingBranch {
    name: String,
    #[serde(default)]
    parent: Option<String>,
    before: String,
    fork: String,
    #[serde(default)]
    remote_head: Option<String>,
}

const PENDING_STACK_FILE: &str = "gitmage-stack-rebase.json";

fn pending_path(path: &str) -> AppResult<std::path::PathBuf> {
    metadata_path(path, PENDING_STACK_FILE)
}

pub fn stack_rebase_pending(path: &str) -> AppResult<bool> {
    Ok(pending_path(path)?.is_file())
}

fn read_pending_file(file: &Path) -> AppResult<Option<PendingStack>> {
    let bytes = std::fs::read(file)?;
    Ok(serde_json::from_slice::<PendingStack>(&bytes).ok()
        .filter(|state| state.format_version == pending_format_version()))
}

fn read_pending(path: &str) -> AppResult<Option<PendingStack>> {
    read_pending_file(&pending_path(path)?)
}

/// A plain Git rebase does not require a GitMage receipt.
pub(super) fn stack_rebase_state(git_dir: &Path, git_active: bool) -> (bool, bool) {
    let file = git_dir.join(PENDING_STACK_FILE);
    let pending = file.is_file();
    let abort_only = pending && (!git_active || !matches!(read_pending_file(&file), Ok(Some(_))));
    (pending, abort_only)
}

fn persist_pending(path: &str, state: &PendingStack) -> AppResult<()> {
    let file = pending_path(path)?;
    let parent = file.parent().ok_or_else(|| AppError::Git("Missing Git directory".into()))?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(temp.as_file_mut(), state)
        .map_err(|error| AppError::Git(format!("Could not save the paused stack rebase: {error}")))?;
    temp.persist(file).map_err(|error| error.error)?;
    Ok(())
}

fn clear_pending(path: &str) -> AppResult<()> {
    match std::fs::remove_file(pending_path(path)?) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result.map_err(Into::into),
    }
}

fn restore_original(path: &str, state: &PendingStack) -> AppResult<()> {
    let target = match state.original_ref.as_deref() {
        Some(reference) => tip(path, reference)?,
        None => state.original.clone(),
    };
    replay_git(path, state.feature_finish.is_some(), &["checkout", "--detach", &target])?;
    if let Some(reference) = &state.original_ref {
        git(path, &["symbolic-ref", "HEAD", reference])?;
    }
    clear_pending(path)
}

fn rebase_active(path: &str) -> AppResult<bool> {
    for name in ["rebase-merge", "rebase-apply"] {
        let marker = git(path, &["rev-parse", "--git-path", name])?;
        if Path::new(path).join(marker).exists() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn record_replayed_tip(path: &str, state: &mut PendingStack) -> AppResult<()> {
    let branch = state.branches.get(state.updates.len())
        .ok_or_else(|| AppError::Git("The paused stack has no branch to continue".into()))?;
    state.updates.push(StackBranchUpdate {
        branch: branch.name.clone(),
        before: branch.before.clone(),
        after: tip(path, "HEAD")?,
        remote_head: branch.remote_head.clone(),
    });
    Ok(())
}

fn resume_stack(path: &str, mut state: PendingStack) -> AppResult<Option<Vec<StackBranchUpdate>>> {
    let feature_finish = state.feature_finish.is_some();
    let result = (|| {
        while let Some(branch) = state.branches.get(state.updates.len()) {
            let parent = match &branch.parent {
                Some(name) => state.updates.iter().find(|update| update.branch == *name),
                None => state.updates.last(),
            };
            let onto = parent.map_or(state.base.as_str(), |update| update.after.as_str());
            replay_git(path, feature_finish, &["checkout", "--detach", &branch.before])?;
            let mut args = vec!["rebase", "--no-update-refs", "--no-autostash"];
            if state.feature_finish.is_some() && super::signing_config(path)?.sign {
                args.push("--gpg-sign");
            }
            args.extend(["--onto", onto, &branch.fork]);
            if let Err(error) = replay_git(path, feature_finish, &args) {
                if rebase_active(path)? && !git(path, &["ls-files", "--unmerged"])?.is_empty() {
                    persist_pending(path, &state)?;
                    return Ok(None);
                }
                return Err(error);
            }
            record_replayed_tip(path, &mut state)?;
            persist_pending(path, &state)?;
        }
        let refs = state.updates.iter().map(|update| branch_ref(path, &update.branch))
            .collect::<AppResult<Vec<_>>>()?;
        check_worktrees(path, &refs)?;
        let destination = state.original_ref.as_ref()
            .and_then(|reference| refs.iter().position(|candidate| candidate == reference))
            .map_or(state.original.as_str(), |index| state.updates[index].after.as_str());
        replay_git(path, feature_finish, &["checkout", "--detach", destination])?;
        let receipt = if !state.pulls.is_empty() && state.updates.iter().any(|update| update.before != update.after) {
            Some(prepare_receipt(path, &StackReceipt {
                pulls: state.pulls.clone(),
                repository: state.repository.clone(),
                updates: state.updates.clone(),
                published: false,
            })?)
        } else {
            None
        };
        update_refs(path, &state.updates, "GitMage PR stack")?;
        if let Some((temp, file)) = receipt {
            temp.persist(file).map_err(|error| error.error)?;
        }
        if let Some(reference) = &state.original_ref {
            git(path, &["symbolic-ref", "HEAD", reference])?;
        }
        clear_pending(path)?;
        Ok(Some(state.updates.clone()))
    })();

    if result.is_err() {
        if rebase_active(path)? {
            replay_git(path, feature_finish, &["rebase", "--abort"])?;
        }
        restore_original(path, &state)?;
    }
    if matches!(result, Ok(Some(_))) {
        if let Some(develop) = &state.feature_finish {
            let branch = &state.branches[0];
            let develop_before = tip(path, &branch_ref(path, develop)?)?;
            if develop_before != state.base {
                return Err(AppError::Git(format!(
                    "Branch '{develop}' moved during the feature rebase. The feature branch is retained"
                )));
            }
            super::gitflow::merge_finished_feature(path, &branch.name, develop)?;
            save_feature_undo(path, &FeatureFinishUndo {
                develop: develop.clone(),
                develop_before,
                develop_after: tip(path, "HEAD")?,
                feature: branch.name.clone(),
                feature_before: branch.before.clone(),
            })?;
            super::gitflow::refresh_flow_submodules_except(path, &state.preserve_submodules)?;
        }
    }
    result
}

/// Replay local branches in base-to-tip order. Conflicts pause on detached HEAD
/// while the original refs remain available until the full stack is ready.
pub fn rebase_stack(
    path: &str,
    base: &str,
    branches: &[String],
    parents: &[String],
    pulls: &[i64],
    remote_heads: &[Option<String>],
) -> AppResult<Option<Vec<StackBranchUpdate>>> {
    start_stack(path, base, branches, parents, pulls, remote_heads, None)
}

pub(super) fn rebase_feature_for_gitflow(path: &str, develop: &str, branch: &str) -> AppResult<()> {
    start_stack(
        path, develop, &[branch.into()], &[develop.into()], &[], &[], Some(develop),
    ).map(|_| ())
}

fn start_stack(
    path: &str,
    base: &str,
    branches: &[String],
    parents: &[String],
    pulls: &[i64],
    remote_heads: &[Option<String>],
    feature_finish: Option<&str>,
) -> AppResult<Option<Vec<StackBranchUpdate>>> {
    ensure_ready(path, feature_finish.is_some())?;
    if stack_rebase_pending(path)? {
        return Err(AppError::Git("Resume or abort the pending stack rebase first".into()));
    }
    if branches.is_empty() || branches.len() != parents.len() || branches.iter().any(|branch| branch == base) {
        return Err(AppError::Git("Select a nonempty stack above its base branch".into()));
    }
    if !remote_heads.is_empty() && remote_heads.len() != branches.len() {
        return Err(AppError::Git("Expected a remote head for each stack branch".into()));
    }
    let base_tip = tip(path, &branch_ref(path, base)?)?;
    let refs = branches.iter()
        .map(|branch| branch_ref(path, branch))
        .collect::<AppResult<Vec<_>>>()?;
    let distinct = refs.iter().collect::<std::collections::HashSet<_>>();
    if distinct.len() != refs.len() {
        return Err(AppError::Git("A branch occurs more than once in the stack".into()));
    }
    check_worktrees(path, &refs)?;

    let mut pending = Vec::with_capacity(refs.len());
    let mut originals = std::collections::HashMap::from([(base, base_tip.clone())]);
    for (index, ((name, parent), reference)) in branches.iter().zip(parents).zip(&refs).enumerate() {
        let previous = originals.get(parent.as_str())
            .ok_or_else(|| AppError::Git(format!("Parent '{parent}' must appear before '{name}' in the stack")))?;
        let before = tip(path, reference)?;
        let fork = git(path, &["merge-base", "--all", previous, &before])?;
        if fork.contains('\n') {
            return Err(AppError::Git("Stack branch has multiple merge bases".into()));
        }
        originals.insert(name.as_str(), before.clone());
        pending.push(PendingBranch {
            name: name.clone(),
            parent: Some(parent.clone()),
            before,
            fork,
            remote_head: remote_heads.get(index).cloned().flatten(),
        });
    }
    let state = PendingStack {
        format_version: pending_format_version(),
        pulls: pulls.to_vec(),
        repository: repository_identity(path),
        feature_finish: feature_finish.map(str::to_owned),
        preserve_submodules: if feature_finish.is_some() {
            super::gitflow::changed_submodule_heads(path)?
        } else {
            Vec::new()
        },
        original: tip(path, "HEAD")?,
        original_ref: git(path, &["symbolic-ref", "-q", "HEAD"]).ok(),
        base: base_tip,
        branches: pending,
        updates: Vec::new(),
    };
    // Keep an abort point even if the application stops before Git reports a
    // conflict or between replaying two branches.
    persist_pending(path, &state)?;
    resume_stack(path, state)
}

pub fn continue_stack_rebase(path: &str) -> AppResult<Option<Vec<StackBranchUpdate>>> {
    let mut state = read_pending(path)?
        .ok_or_else(|| AppError::Git("This paused stack rebase is incompatible. Abort it and start again.".into()))?;
    if !rebase_active(path)? {
        return Err(AppError::Git("The paused stack no longer has an active Git rebase. Abort it and start again.".into()));
    }
    replay_git(path, state.feature_finish.is_some(), &["rebase", "--continue"])?;
    record_replayed_tip(path, &mut state)?;
    persist_pending(path, &state)?;
    resume_stack(path, state)
}

pub fn abort_stack_rebase(path: &str) -> AppResult<()> {
    let state = read_pending(path)?;
    if rebase_active(path)? {
        replay_git(path, state.as_ref().is_some_and(|state| state.feature_finish.is_some()), &["rebase", "--abort"])?;
    }
    if let Some(state) = state {
        restore_original(path, &state)
    } else {
        // Let Git restore its own checkout. An unknown receipt must never
        // determine which branch or commit GitMage checks out.
        clear_pending(path)
    }
}

#[derive(Deserialize, Serialize)]
struct FeatureFinishUndo {
    develop: String,
    develop_before: String,
    develop_after: String,
    feature: String,
    feature_before: String,
}

fn feature_undo_path(path: &str) -> AppResult<std::path::PathBuf> {
    metadata_path(path, "gitmage-flow-undo.json")
}

fn save_feature_undo(path: &str, receipt: &FeatureFinishUndo) -> AppResult<()> {
    let file = feature_undo_path(path)?;
    let parent = file.parent().ok_or_else(|| AppError::Git("Missing Git directory".into()))?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(temp.as_file_mut(), receipt)
        .map_err(|error| AppError::Git(format!("Could not save GitFlow undo: {error}")))?;
    temp.persist(file).map_err(|error| error.error)?;
    Ok(())
}

pub(super) fn undo_finished_feature(path: &str) -> AppResult<Option<String>> {
    let file = feature_undo_path(path)?;
    let bytes = match std::fs::read(&file) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    let receipt: FeatureFinishUndo = serde_json::from_slice(&bytes)
        .map_err(|error| AppError::Git(format!("Could not read GitFlow undo: {error}")))?;
    let develop = branch_ref(path, &receipt.develop)?;
    let feature = branch_ref(path, &receipt.feature)?;
    if git(path, &["symbolic-ref", "-q", "HEAD"]).ok().as_deref() != Some(&develop)
        || tip(path, "HEAD")? != receipt.develop_after
    {
        return Ok(None);
    }

    ensure_ready(path, true)?;
    if tip(path, &feature).is_ok() {
        return Err(AppError::Git(format!("Branch '{}' already exists", receipt.feature)));
    }
    let feature_before = tip(path, &receipt.feature_before)?;
    let develop_before = tip(path, &receipt.develop_before)?;
    if feature_before != receipt.feature_before || develop_before != receipt.develop_before {
        return Err(AppError::Git("GitFlow undo requires the original commit IDs".into()));
    }
    git(path, &["checkout", "--no-recurse-submodules", "--detach", &feature_before])?;
    let updates = [
        StackBranchUpdate {
            branch: receipt.develop.clone(),
            before: receipt.develop_after.clone(),
            after: develop_before,
            remote_head: None,
        },
        StackBranchUpdate {
            branch: receipt.feature.clone(),
            before: "0".repeat(feature_before.len()),
            after: feature_before,
            remote_head: None,
        },
    ];
    if let Err(error) = update_refs(path, &updates, "Undo GitMage feature finish") {
        git(path, &["checkout", "--no-recurse-submodules", "--detach", &receipt.develop_after])?;
        git(path, &["symbolic-ref", "HEAD", &develop])?;
        return Err(error);
    }
    git(path, &["symbolic-ref", "HEAD", &feature])?;
    std::fs::remove_file(file)?;
    Ok(Some(format!("Restored {} and {}", receipt.feature, receipt.develop)))
}

/// Restore the entire stack only if every ref still matches its rebased tip.
pub fn undo_stack_rebase(path: &str, updates: &[StackBranchUpdate]) -> AppResult<()> {
    ensure_idle(path)?;
    let mut refs = Vec::with_capacity(updates.len());
    let mut reverse = Vec::with_capacity(updates.len());
    for update in updates.iter().filter(|update| update.before != update.after) {
        let reference = branch_ref(path, &update.branch)?;
        if tip(path, &reference)? != update.after {
            return Err(AppError::Git(format!(
                "Branch '{}' moved after the stack rebase", update.branch
            )));
        }
        let old_commit = tip(path, &update.before)?;
        if old_commit != update.before {
            return Err(AppError::Git("Expected the original stack commit ID".into()));
        }
        refs.push(reference);
        reverse.push(StackBranchUpdate {
            branch: update.branch.clone(),
            before: update.after.clone(),
            after: old_commit,
            remote_head: None,
        });
    }
    if reverse.is_empty() {
        return Err(AppError::Git("No stack rebase to undo".into()));
    }
    check_worktrees(path, &refs)?;
    let original_ref = git(path, &["symbolic-ref", "-q", "HEAD"]).ok();
    let checked_out = original_ref.as_ref()
        .and_then(|reference| refs.iter().position(|candidate| candidate == reference));
    if let Some(index) = checked_out {
        ensure_clean(path)?;
        git(path, &["checkout", "--detach", &reverse[index].after])?;
    }
    let result = update_refs(path, &reverse, "Undo GitMage PR stack");
    if let (Some(index), Some(reference)) = (checked_out, original_ref) {
        if result.is_err() {
            git(path, &["checkout", "--detach", &reverse[index].before])?;
        }
        // An external Git process may have moved the branch while HEAD was
        // detached. Reattach only if the checkout still matches that branch.
        let expected = if result.is_ok() { &reverse[index].after } else { &reverse[index].before };
        if tip(path, &reference).is_ok_and(|tip| tip == *expected)
            && tip(path, "HEAD").is_ok_and(|tip| tip == *expected)
        {
            git(path, &["symbolic-ref", "HEAD", &reference])?;
        } else if result.is_ok() {
            return Err(AppError::Git("The branch moved while restoring the stack. HEAD remains detached.".into()));
        }
    }
    result
}

/// Push only the rewritten tips, using an exact lease for each destination.
pub fn push_stack(path: &str, updates: &[StackBranchUpdate], credentials: &NetworkCredentials) -> AppResult<()> {
    let expected = crate::forge::require_ref(path)?;
    if expected.provider != crate::forge::Provider::GitHub {
        return Err(AppError::Git("Expected a GitHub repository".into()));
    }
    let remote = git(path, &["remote"])?.lines().map(str::to_owned).collect::<Vec<_>>();
    let remote = remote.iter().find(|name| name.as_str() == "origin")
        .or_else(|| remote.first())
        .ok_or_else(|| AppError::Git("No remote configured for the stack".into()))?;
    let push_urls = git(path, &["remote", "get-url", "--push", "--all", "--", remote])?;
    let mut urls = push_urls.lines();
    let destination = urls.next().and_then(|url| crate::forge::repo_ref(url, Some(&expected.host)));
    if urls.next().is_some() || destination != Some(expected) {
        return Err(AppError::Git("The push remote does not match the GitHub PR repository".into()));
    }

    push_stack_to(path, remote, updates, credentials)
}

fn push_stack_to(path: &str, remote: &str, updates: &[StackBranchUpdate], credentials: &NetworkCredentials) -> AppResult<()> {
    let mut leases = Vec::new();
    let mut refspecs = Vec::new();
    for update in updates.iter().filter(|update| update.before != update.after) {
        let reference = branch_ref(path, &update.branch)?;
        if tip(path, &reference)? != update.after || tip(path, &update.before)? != update.before {
            return Err(AppError::Git(format!(
                "Branch '{}' moved after the stack rebase", update.branch
            )));
        }
        let expected = update.remote_head.as_deref().unwrap_or(&update.before);
        if !matches!(expected.len(), 40 | 64) || !expected.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(AppError::Git("Expected the GitHub pull request head commit ID".into()));
        }
        if git(path, &["merge-base", "--is-ancestor", expected, &update.before]).is_err() {
            return Err(AppError::Git(format!(
                "The local branch '{}' did not include the GitHub PR head before rebase", update.branch
            )));
        }
        if expected == update.after {
            continue;
        }
        leases.push(format!("--force-with-lease={reference}:{expected}"));
        refspecs.push(format!("{}:{reference}", update.after));
    }
    if refspecs.is_empty() {
        return Err(AppError::Git("No rewritten branches to publish".into()));
    }
    let mut args = vec!["push", "--atomic", "--no-follow-tags"];
    args.extend(leases.iter().map(String::as_str));
    args.extend(["--", remote]);
    args.extend(refspecs.iter().map(String::as_str));
    super::ops::run_with_credentials(path, &args, true, credentials)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incompatible_stack_can_be_aborted_by_git_without_interpreting_its_metadata() {
        let fixture = tempfile::tempdir().unwrap();
        let directory = fixture.path();
        let path = directory.to_str().unwrap();
        git(path, &["init", "-b", "main"]).unwrap();
        git(path, &["config", "user.name", "Test"]).unwrap();
        git(path, &["config", "user.email", "test@example.com"]).unwrap();
        let tracked = directory.join("tracked");
        std::fs::write(&tracked, "base\n").unwrap();
        git(path, &["add", "tracked"]).unwrap();
        git(path, &["commit", "-m", "root"]).unwrap();
        git(path, &["checkout", "-b", "feature"]).unwrap();
        std::fs::write(&tracked, "feature\n").unwrap();
        git(path, &["commit", "-am", "feature"]).unwrap();
        let original = tip(path, "HEAD").unwrap();
        git(path, &["checkout", "main"]).unwrap();
        std::fs::write(&tracked, "main\n").unwrap();
        git(path, &["commit", "-am", "main"]).unwrap();
        git(path, &["checkout", "feature"]).unwrap();
        assert!(git(path, &["rebase", "main"]).is_err());
        let native_status = super::super::status(path).unwrap();
        assert!(native_status.rebase_in_progress);
        assert!(!native_status.rebase_abort_only);
        let incompatible = serde_json::json!({
            "format_version": 99,
            "original": original,
            "original_ref": "refs/heads/feature",
            "base": tip(path, "main").unwrap(),
            "branches": [],
            "updates": [],
        });
        std::fs::write(pending_path(path).unwrap(), incompatible.to_string()).unwrap();

        let status = super::super::status(path).unwrap();
        assert!(status.rebase_in_progress && status.rebase_abort_only);
        assert!(continue_stack_rebase(path).unwrap_err().to_string().contains("incompatible"));
        assert!(rebase_active(path).unwrap());
        abort_stack_rebase(path).unwrap();
        assert!(!stack_rebase_pending(path).unwrap());
        assert!(!rebase_active(path).unwrap());
        assert_eq!(tip(path, "HEAD").unwrap(), original);
        assert_eq!(git(path, &["symbolic-ref", "--short", "HEAD"]).unwrap(), "feature");
        assert_eq!(crate::git::read_test_text(tracked), "feature\n");
    }

    #[test]
    fn undo_ignores_unchanged_refs_and_preserves_a_dirty_unrelated_checkout() {
        let fixture = tempfile::tempdir().unwrap();
        let directory = fixture.path();
        let repo = directory.join("repo");
        std::fs::create_dir(&repo).unwrap();
        let path = repo.to_str().unwrap();
        git(path, &["init", "-b", "main"]).unwrap();
        git(path, &["config", "user.name", "Test"]).unwrap();
        git(path, &["config", "user.email", "test@example.com"]).unwrap();
        git(path, &["commit", "--allow-empty", "-m", "root"]).unwrap();
        let before = tip(path, "HEAD").unwrap();
        git(path, &["branch", "unchanged"]).unwrap();
        git(path, &["checkout", "-b", "rewritten"]).unwrap();
        git(path, &["commit", "--allow-empty", "-m", "rewritten tip"]).unwrap();
        let after = tip(path, "HEAD").unwrap();
        git(path, &["checkout", "main"]).unwrap();

        let other = directory.join("other-worktree");
        git(path, &["worktree", "add", other.to_str().unwrap(), "unchanged"]).unwrap();
        std::fs::write(repo.join("local-notes"), "preserve this").unwrap();
        let updates = [
            StackBranchUpdate { branch: "unchanged".into(), before: before.clone(), after: before.clone(), remote_head: None },
            StackBranchUpdate { branch: "rewritten".into(), before: before.clone(), after, remote_head: None },
        ];
        git(path, &["checkout", "rewritten"]).unwrap();
        assert!(undo_stack_rebase(path, &updates).is_err());
        assert_eq!(tip(path, "rewritten").unwrap(), updates[1].after);
        git(path, &["checkout", "main"]).unwrap();
        undo_stack_rebase(path, &updates).unwrap();
        assert_eq!(tip(path, "rewritten").unwrap(), before);
        assert_eq!(git(path, &["symbolic-ref", "--short", "HEAD"]).unwrap(), "main");
        assert_eq!(std::fs::read_to_string(repo.join("local-notes")).unwrap(), "preserve this");
        assert_eq!(git(other.to_str().unwrap(), &["symbolic-ref", "--short", "HEAD"]).unwrap(), "unchanged");
    }

    #[test]
    fn publishes_local_commits_above_original_remote_head() {
        let fixture = tempfile::tempdir().unwrap();
        let local = fixture.path().join("local");
        let bare = fixture.path().join("remote.git");
        std::fs::create_dir(&local).unwrap();
        std::fs::create_dir(&bare).unwrap();
        let path = local.to_str().unwrap();
        let remote = bare.to_str().unwrap();
        git(path, &["init", "-b", "main"]).unwrap();
        git(path, &["config", "user.name", "Test"]).unwrap();
        git(path, &["config", "user.email", "test@example.com"]).unwrap();
        git(path, &["commit", "--allow-empty", "-m", "root"]).unwrap();
        git(path, &["checkout", "-b", "feature"]).unwrap();
        git(path, &["commit", "--allow-empty", "-m", "public"]).unwrap();
        let public = tip(path, "HEAD").unwrap();
        git(remote, &["init", "--bare"]).unwrap();
        git(path, &["remote", "add", "fixture", remote]).unwrap();
        git(path, &["push", "fixture", "main", "feature"]).unwrap();
        git(path, &["commit", "--allow-empty", "-m", "local only"]).unwrap();
        git(path, &["checkout", "main"]).unwrap();
        git(path, &["commit", "--allow-empty", "-m", "base advances"]).unwrap();

        let updates = rebase_stack(
            path, "main", &["feature".into()], &["main".into()], &[20], &[Some(public.clone())],
        ).unwrap().unwrap();
        assert_ne!(updates[0].before, public);
        assert_ne!(updates[0].before, updates[0].after);
        push_stack_to(path, "fixture", &updates, &NetworkCredentials::default()).unwrap();
        assert_eq!(tip(remote, "feature").unwrap(), updates[0].after);
        assert_eq!(git(remote, &["log", "-2", "--format=%s", "feature"]).unwrap(), "local only\npublic");
    }

    #[test]
    fn replays_two_branches_and_preserves_a_checked_out_tip() {
        let dir = std::env::temp_dir().join(format!("gitmage-stack-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.to_str().unwrap();
        git(path, &["init", "-b", "main"]).unwrap();
        git(path, &["config", "user.name", "Test"]).unwrap();
        git(path, &["config", "user.email", "test@example.com"]).unwrap();
        git(path, &["commit", "--allow-empty", "-m", "root"]).unwrap();
        git(path, &["checkout", "-b", "first"]).unwrap();
        std::fs::write(dir.join("first"), "first").unwrap();
        git(path, &["add", "first"]).unwrap();
        git(path, &["commit", "-m", "first change"]).unwrap();
        git(path, &["checkout", "-b", "second"]).unwrap();
        std::fs::write(dir.join("second"), "second").unwrap();
        git(path, &["add", "second"]).unwrap();
        git(path, &["commit", "-m", "second change"]).unwrap();
        git(path, &["checkout", "main"]).unwrap();
        std::fs::write(dir.join("base"), "base").unwrap();
        git(path, &["add", "base"]).unwrap();
        git(path, &["commit", "-m", "base advances"]).unwrap();
        git(path, &["checkout", "second"]).unwrap();

        let remote = dir.join(".git").join("fixture-remote");
        std::fs::create_dir(&remote).unwrap();
        let remote_path = remote.to_str().unwrap();
        git(remote_path, &["init", "--bare"]).unwrap();
        git(path, &["remote", "add", "fixture", remote_path]).unwrap();
        git(path, &["push", "fixture", "main", "first", "second"]).unwrap();

        let updates = rebase_stack(path, "main", &["first".into(), "second".into()], &["main".into(), "first".into()], &[42, 43], &[]).unwrap().unwrap();
        assert_eq!(updates.len(), 2);
        let receipt = stack_receipt(path, 43).unwrap().unwrap();
        assert_eq!(receipt.updates[0].before, updates[0].before);
        assert!(stack_receipt(path, 99).unwrap().is_none());
        assert_eq!(tip(path, "first^").unwrap(), tip(path, "main").unwrap());
        assert_eq!(tip(path, "second^").unwrap(), tip(path, "first").unwrap());
        assert_eq!(git(path, &["symbolic-ref", "--short", "HEAD"]).unwrap(), "second");
        assert!(dir.join("base").exists());
        assert!(dir.join("first").exists());
        assert!(dir.join("second").exists());
        assert!(git(path, &["status", "--porcelain"]).unwrap().is_empty());

        let remote_main = tip(remote_path, "main").unwrap();
        git(remote_path, &["update-ref", "refs/heads/second", &remote_main]).unwrap();
        assert!(push_stack_to(path, "fixture", &updates, &NetworkCredentials::default()).is_err());
        assert_eq!(tip(remote_path, "first").unwrap(), updates[0].before);
        assert_eq!(tip(remote_path, "second").unwrap(), remote_main);
        git(remote_path, &["update-ref", "refs/heads/second", &updates[1].before]).unwrap();
        push_stack_to(path, "fixture", &updates, &NetworkCredentials::default()).unwrap();

        undo_stack_receipt(path, 43).unwrap();
        assert!(stack_receipt(path, 42).unwrap().is_none());
        assert_eq!(tip(remote_path, "first").unwrap(), updates[0].after);
        assert_eq!(tip(remote_path, "second").unwrap(), updates[1].after);
        assert_eq!(tip(path, "first").unwrap(), updates[0].before);
        assert_eq!(tip(path, "second").unwrap(), updates[1].before);
        assert_eq!(git(path, &["symbolic-ref", "--short", "HEAD"]).unwrap(), "second");
        assert!(!dir.join("base").exists());
        assert!(git(path, &["status", "--porcelain"]).unwrap().is_empty());
        let updates = rebase_stack(path, "main", &["first".into(), "second".into()], &["main".into(), "first".into()], &[42, 43], &[]).unwrap().unwrap();

        git(path, &["checkout", "first"]).unwrap();
        std::fs::write(dir.join("second"), "conflicting first-branch version").unwrap();
        git(path, &["add", "second"]).unwrap();
        git(path, &["commit", "-m", "competing change"]).unwrap();
        git(path, &["checkout", "second"]).unwrap();
        let first = tip(path, "first").unwrap();
        let second = tip(path, "second").unwrap();

        assert!(undo_stack_rebase(path, &updates).is_err());
        assert!(rebase_stack(path, "main", &["first".into(), "second".into()], &["main".into(), "first".into()], &[42, 43], &[]).unwrap().is_none());
        assert!(stack_rebase_pending(path).unwrap());
        abort_stack_rebase(path).unwrap();
        assert_eq!(tip(path, "first").unwrap(), first);
        assert_eq!(tip(path, "second").unwrap(), second);
        assert_eq!(git(path, &["symbolic-ref", "--short", "HEAD"]).unwrap(), "second");
        assert!(git(path, &["status", "--porcelain"]).unwrap().is_empty());

        assert!(rebase_stack(path, "main", &["first".into(), "second".into()], &["main".into(), "first".into()], &[42, 43], &[]).unwrap().is_none());
        assert_eq!(tip(path, "first").unwrap(), first);
        assert_eq!(tip(path, "second").unwrap(), second);
        assert!(continue_stack_rebase(path).is_err());
        std::fs::write(dir.join("second"), "resolved\n").unwrap();
        git(path, &["add", "second"]).unwrap();
        let continued = continue_stack_rebase(path).unwrap().unwrap();
        assert!(!stack_rebase_pending(path).unwrap());
        assert_eq!(continued.len(), 2);
        assert_eq!(tip(path, "second^").unwrap(), tip(path, "first").unwrap());
        assert_eq!(git(path, &["symbolic-ref", "--short", "HEAD"]).unwrap(), "second");
        assert_eq!(std::fs::read_to_string(dir.join("second")).unwrap(), "resolved\n");

        git(path, &["checkout", "-b", "third", "first"]).unwrap();
        std::fs::write(dir.join("third"), "parallel branch\n").unwrap();
        git(path, &["add", "third"]).unwrap();
        git(path, &["commit", "-m", "parallel branch change"]).unwrap();
        git(path, &["checkout", "main"]).unwrap();
        std::fs::write(dir.join("advance"), "new base change\n").unwrap();
        git(path, &["add", "advance"]).unwrap();
        git(path, &["commit", "-m", "base advances again"]).unwrap();
        let branches = ["first".into(), "second".into(), "third".into()];
        let parents = ["main".into(), "first".into(), "first".into()];
        let result = rebase_stack(path, "main", &branches, &parents, &[42, 43, 44], &[]).unwrap().unwrap();
        assert_eq!(result.len(), 3);
        git(path, &["merge-base", "--is-ancestor", "main", "first"]).unwrap();
        assert_eq!(tip(path, "second^").unwrap(), tip(path, "first").unwrap());
        assert_eq!(tip(path, "third^").unwrap(), tip(path, "first").unwrap());
        assert!(!dir.join("third").exists(), "original main still checked out");
        assert_eq!(stack_receipt(path, 44).unwrap().unwrap().updates.len(), 3);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
