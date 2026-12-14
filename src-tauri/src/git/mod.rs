//! Git operations backed by the configured Git executable.

pub mod cmd;
mod commit;
mod discard;
mod gitflow;
mod graph;
mod history;
mod hunk;
mod keys;
mod ignore;
mod lfs;
mod ops;
mod profile;
mod rebase_stack;
mod remotes;
mod signing;
mod stage;
mod stash;
mod status;
mod submodule;
mod worktree;

pub use discard::{discard_all, discard_staged, has_staged_discard, undo_staged_discard};
pub use commit::{commit_detail, commit_diff, diff_sides, range_patch, wip_diff};
pub use graph::{default_graph_refs, graph, graph_more, graph_reachable};
pub use gitflow::{gitflow_finish, gitflow_finish_rebased_feature, gitflow_init, gitflow_set_update_submodules, gitflow_start, gitflow_status};
pub use history::{blame_at, file_history};
pub use ignore::ignore_and_untrack;
pub use hunk::{apply_hunk, discard_hunk, file_hunks};
pub use keys::{gpg_keygen, ssh_keygen};
pub use lfs::{lfs_lock, lfs_pull, lfs_status, lfs_track, lfs_unlock};
pub use stash::{stash_apply, stash_drop, stash_list, stash_pop, stash_save};
pub use submodule::{checkout_submodule_changes, CheckoutSubmoduleChange, submodule_list, submodule_sync, submodule_update};
pub use submodule::{autostash_submodules, AutostashSubmodule};
pub use worktree::{
    existing_worktree,
    validate_new_worktree_branch, worktree_add, worktree_list, worktree_lock, worktree_prune, worktree_remove, NewWorktreeBranch,
};
pub(crate) use ops::cloud_conflict_snapshot;
pub use ops::{
    CloneCredential, NetworkCredentials,
    PatchApplication, apply_cloud_patch, apply_local_patch, apply_without_commit, checkout_tracking_branch, diff_pull_commits, preview_remote_merge,
    preview_remote_merge_automatically, preview_team_merge_conflicts, MergePreview, TeamMergeConflict,
    branch_delete, branch_delete_remote, branch_list, branch_rename, checkout_confirmed, checkout_pull_head, cherry_pick, clone, fetch_pull_head,
    conflict_content, create_branch, create_branch_at, fetch, init, last_action, launch_difftool,
    launch_mergetool, list_branches, merge, merge_abort, merge_fast_forward, remote_merge_relation, RemoteMergeRelation,
    merge_continue, pull, push, rebase, rebase_abort, rebase_continue, rebase_interactive,
    rebase_todo_commits, reset, resolve_side, revert, sequencer_abort, sequencer_continue, stage_submodules_and_continue,
    ssh_key_from_config, tag_create, tag_delete, tag_list, head_drop, HeadDropResult, redo, undo, write_resolution,
};
pub use rebase_stack::{abort_stack_rebase, continue_stack_rebase, push_stack_receipt, rebase_stack, stack_rebase_pending, stack_receipt, undo_stack_receipt, StackReceipt};
pub use profile::{apply_profile, identity};
pub use remotes::{remote_add, remote_list, remote_remove, remote_rename, remote_set_url};
pub use signing::{set_signing, signing_config};
pub use stage::{commit, stage, stage_all, unstage, unstage_all};
pub use status::{file_status, status};

use crate::error::{AppError, AppResult};

/// Validate that the selected folder is a repository root.
pub fn validate(path: &str) -> AppResult<()> {
    if let Some(directory) = repository_trust_required(path)? {
        return Err(AppError::Git(format!("Git requires trust for '{directory}'")));
    }
    Ok(())
}

pub fn repository_trust_required(path: &str) -> AppResult<Option<String>> {
    let output = cmd::repo_git_command(path)
        .env("LC_ALL", "C")
        .env("LANGUAGE", "C")
        .args(["rev-parse", "--show-prefix"])
        .output()
        .map_err(|error| AppError::Git(format!("Could not run Git: {error}")))?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        let reported = error.lines().find_map(|line| {
            line.strip_prefix("fatal: detected dubious ownership in repository at '")?
                .strip_suffix('\'')
        });
        if let Some(reported) = reported {
            let canonical = std::fs::canonicalize(path)?;
            if std::fs::canonicalize(reported)? != canonical {
                return Err(AppError::Git("Select the root of the Git repository".into()));
            }
            let directory = canonical.to_str()
                .ok_or_else(|| AppError::Git("Expected a UTF-8 repository path".into()))?;
            #[cfg(windows)]
            let directory = if let Some(unc) = directory.strip_prefix(r"\\?\UNC\") {
                format!("//{}", unc.replace('\\', "/"))
            } else {
                directory.trim_start_matches(r"\\?\").replace('\\', "/")
            };
            if directory.ends_with("/*") || directory.contains(['\n', '\r']) {
                return Err(AppError::Git("Git cannot trust this path as a single repository".into()));
            }
            return Ok(Some(directory.to_string()));
        }
        return Err(AppError::Git(error.trim().into()));
    }
    if !String::from_utf8_lossy(&output.stdout).trim_end_matches(['\r', '\n']).is_empty() {
        return Err(AppError::Git("Select the root of the Git repository".into()));
    }
    Ok(None)
}

pub fn trust_repository(directory: &str) -> AppResult<()> {
    let output = cmd::git_command()
        .args(["config", "--global", "--add", "safe.directory", directory])
        .output()?;
    if !output.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&output.stderr).trim().into()));
    }
    Ok(())
}

/// Current branch short name, or `None` if detached.
pub fn current_branch(path: &str) -> Option<String> {
    let output = cmd::repo_git_command(path)
        .args(["symbolic-ref", "--quiet", "--short", "HEAD"]).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim_end().to_owned())
}

#[cfg(test)]
fn read_test_text(path: impl AsRef<std::path::Path>) -> String {
    // These fixtures assert text content across Git's checkout line-ending policies.
    std::fs::read_to_string(path).unwrap().replace("\r\n", "\n")
}

#[cfg(test)]
mod trust_tests {
    use super::*;

    #[test]
    fn trusts_only_the_confirmed_repository_in_an_isolated_global_config() {
        const FIXTURE: &str = "GITMAGE_TRUST_TEST_DIRECTORY";
        if let Some(directory) = std::env::var_os(FIXTURE) {
            let directory = std::path::PathBuf::from(directory);
            let root = directory.join("project & team's repo");
            let neighbor = directory.join("untouched");
            let run = |cwd: &std::path::Path, args: &[&str]| {
                let output = cmd::git_command().current_dir(cwd).args(args).output().unwrap();
                assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
                String::from_utf8(output.stdout).unwrap()
            };
            for repo in [&root, &neighbor] {
                std::fs::create_dir(repo).unwrap();
                run(repo, &["init", "-q"]);
            }

            let root_path = root.to_str().unwrap();
            let requested = repository_trust_required(root_path).unwrap().unwrap();
            assert!(validate(root_path).is_err());
            assert!(std::path::Path::new(&requested).is_absolute());
            assert!(requested.ends_with("project & team's repo"));
            assert!(repository_trust_required(neighbor.to_str().unwrap()).unwrap().is_some());
            let global = directory.join("gitconfig");
            assert!(!global.exists());

            trust_repository(&requested).unwrap();
            assert_eq!(repository_trust_required(root_path).unwrap(), None);
            assert!(repository_trust_required(neighbor.to_str().unwrap()).unwrap().is_some());
            assert_eq!(run(&root, &["config", "--global", "--get-all", "safe.directory"]).trim(), requested);
            return;
        }

        let temp = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "git::trust_tests::trusts_only_the_confirmed_repository_in_an_isolated_global_config"])
            .env(FIXTURE, temp.path())
            .env("GIT_CONFIG_GLOBAL", temp.path().join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1")
            .status().unwrap();
        assert!(status.success());
        assert!(temp.path().join("gitconfig").is_file(), "the child must exercise Git's trust check");
    }
}
