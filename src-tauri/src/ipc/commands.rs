//! Tauri command surface (SPEC §5.3). Thin wrappers; logic lives in db/git/watcher.
//!
//! Git-backed commands are `async` so Tauri runs them on the async runtime
//! instead of the main thread — a blocking git call (e.g. `fetch`/`pull`/`push`
//! doing network I/O) must never freeze the UI. The fast local-DB and watcher
//! commands stay synchronous.

use tauri::{AppHandle, Manager, State};

use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::git;
use crate::git::cmd::HideConsole;
use crate::agents;
use crate::supervisor::{self, AgentSession, Supervisor};
use crate::terminal::{TermSession, Terminals};
use crate::forge::{self, cloud_patches, Provider};
use crate::model::{
    AgentInfo, BlameLine, BranchList, CommitDetail, ConnectionInfo, DiffSides, FileLog, ForgeInfo,
    ForgeIssue, ForgePull, GeneratedKey, GitflowConfig, GraphPage, Hunk, LfsStatus, Profile,
    RebaseCommit, Remote, RepoMeta, RepoStatus, SigningConfig, StashEntry, Submodule, Worktree,
};
use crate::watcher::{self, Watchers};

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateMetadata {
    rid: tauri::ResourceId,
    current_version: String,
    version: String,
    body: Option<String>,
    raw_json: serde_json::Value,
}

#[tauri::command]
pub async fn check_for_updates(webview: tauri::Webview) -> AppResult<Option<UpdateMetadata>> {
    #[cfg(desktop)]
    {
        use tauri_plugin_updater::UpdaterExt;

        let updater = webview
            .updater_builder()
            .configure_client(crate::http::with_certificate_policy)
            .build()
            .map_err(|error| AppError::Msg(error.to_string()))?;
        let update = updater.check().await.map_err(|error| AppError::Msg(error.to_string()))?;
        Ok(update.map(|update| {
            let current_version = update.current_version.clone();
            let version = update.version.clone();
            let body = update.body.clone();
            let raw_json = update.raw_json.clone();
            UpdateMetadata {
                rid: webview.resources_table().add(update),
                current_version,
                version,
                body,
                raw_json,
            }
        }))
    }
    #[cfg(not(desktop))]
    {
        let _ = webview;
        Ok(None)
    }
}

#[tauri::command]
pub fn list_repos(db: State<Db>) -> AppResult<Vec<RepoMeta>> {
    db.list()
}

#[derive(serde::Serialize)]
#[serde(untagged)]
pub enum OpenRepository {
    Opened(RepoMeta),
    NeedsTrust {
        #[serde(rename = "trustPath")]
        trust_path: String,
    },
}

#[tauri::command]
pub fn open_repo(path: String, db: State<Db>, confirmed_path: Option<String>) -> AppResult<OpenRepository> {
    if let Some(trust_path) = git::repository_trust_required(&path)? {
        if confirmed_path.as_ref() != Some(&trust_path) {
            return Ok(OpenRepository::NeedsTrust { trust_path });
        }
        git::trust_repository(&trust_path)?;
        git::validate(&path)?;
    }
    let name = std::path::Path::new(&path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("repo")
        .to_string();
    db.add_or_touch(&path, &name).map(OpenRepository::Opened)
}

#[tauri::command]
pub fn remove_repo(id: i64, db: State<Db>) -> AppResult<()> {
    db.remove(id)
}

#[tauri::command]
pub fn set_favorite(id: i64, favorite: bool, db: State<Db>) -> AppResult<()> {
    db.set_favorite(id, favorite)
}

#[tauri::command]
pub async fn repo_status(path: String) -> AppResult<RepoStatus> {
    git::status(&path)
}

#[tauri::command]
pub async fn graph_load(
    path: String,
    limit: Option<usize>,
    refs: Option<Vec<String>>,
) -> AppResult<GraphPage> {
    git::graph(&path, limit.unwrap_or(2000), refs)
}

/// Ranked ref set for the default *compact* graph (issue #2) — the front-end
/// passes it straight back as `refs` (like solo/pin) so a many-branch repo
/// opens as a handful of lanes instead of a wall. Empty → caller shows `--all`.
#[tauri::command]
pub async fn graph_default_refs(path: String) -> AppResult<Vec<String>> {
    git::default_graph_refs(&path)
}

/// Append-only next page: `skip` real commits in, up to `limit` more, resuming
/// the lane layout from the `lanes` cursor the previous page returned. `refs`
/// must match the filter used for the first page so the pages line up.
#[tauri::command]
pub async fn graph_reachable(path: String, commits: Vec<String>) -> AppResult<Vec<String>> {
    tauri::async_runtime::spawn_blocking(move || git::graph_reachable(&path, commits))
        .await.map_err(|error| AppError::Msg(format!("Graph lookup failed: {error}")))?
}

#[tauri::command]
pub async fn graph_more(
    path: String,
    skip: usize,
    limit: usize,
    lanes: Vec<Option<String>>,
    refs: Option<Vec<String>>,
) -> AppResult<GraphPage> {
    git::graph_more(&path, skip, limit, lanes, refs)
}

#[tauri::command]
pub async fn commit_detail(path: String, sha: String) -> AppResult<CommitDetail> {
    git::commit_detail(&path, &sha)
}

#[tauri::command]
pub async fn range_patch(path: String, commits: Vec<String>, working_tree: bool) -> AppResult<Vec<u8>> {
    git::range_patch(&path, &commits, working_tree)
}

#[tauri::command]
pub fn gitkraken_has_credential() -> AppResult<bool> {
    cloud_patches::has_credential()
}

#[tauri::command]
pub async fn gitkraken_save_credential(token: String) -> AppResult<()> {
    cloud_patches::save_credential(&token).await
}

#[tauri::command]
pub fn gitkraken_clear_credential() -> AppResult<()> {
    cloud_patches::clear_credential()
}

#[tauri::command]
pub async fn list_cloud_patches(token: String) -> AppResult<Vec<crate::forge::cloud_patches::CloudPatchListItem>> {
    cloud_patches::list_drafts(&cloud_patches::resolve_credential(token)?).await
}

#[tauri::command]
pub async fn read_cloud_patch_draft(
    link: String,
    token: String,
) -> AppResult<crate::forge::cloud_patches::CloudPatchDraft> {
    cloud_patches::read_draft(&link, &cloud_patches::resolve_credential(token)?).await
}

#[tauri::command]
pub async fn read_cloud_patch_access(
    link: String,
    token: String,
) -> AppResult<crate::forge::cloud_patches::PatchAccess> {
    cloud_patches::read_patch_access(&link, &cloud_patches::resolve_credential(token)?).await
}

#[tauri::command]
pub async fn change_cloud_patch_access(
    link: String,
    token: String,
    change: crate::forge::cloud_patches::AccessChange,
) -> AppResult<()> {
    cloud_patches::change_patch_access(&link, &cloud_patches::resolve_credential(token)?, change).await
}

#[tauri::command]
pub async fn download_cloud_patch(id: String, token: String) -> AppResult<Vec<u8>> {
    cloud_patches::download_patch(&id, &cloud_patches::resolve_credential(token)?).await
}

#[tauri::command]
pub async fn preview_cloud_patch(
    path: String,
    commit: Option<String>,
    merge_target: Option<cloud_patches::MergePatchTarget>,
) -> AppResult<crate::forge::cloud_patches::PatchPreview> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::forge::cloud_patches::patch_source(&path, commit.as_deref(), merge_target.as_ref())?.preview()
    }).await.map_err(|error| AppError::Msg(format!("Prepare Cloud Patch task: {error}")))?
}

#[derive(serde::Deserialize)]
pub struct CloudPatchPublication {
    title: String,
    description: String,
    visibility: cloud_patches::Visibility,
}

#[tauri::command]
pub async fn publish_cloud_patch(
    path: String,
    commit: Option<String>,
    merge_target: Option<cloud_patches::MergePatchTarget>,
    fingerprint: String,
    publication: CloudPatchPublication,
    token: String,
) -> AppResult<String> {
    let source = tauri::async_runtime::spawn_blocking(move || {
        cloud_patches::patch_source(&path, commit.as_deref(), merge_target.as_ref())
    }).await.map_err(|error| AppError::Msg(format!("Prepare Cloud Patch task: {error}")))??;
    if source.fingerprint() != fingerprint {
        return Err(AppError::Msg("The patch has changed. Preview it again before publishing.".into()));
    }
    cloud_patches::publish_patch(source, &publication.title, &publication.description, publication.visibility, &cloud_patches::resolve_credential(token)?).await
}

#[tauri::command]
pub async fn sync_team_activity(
    path: String, target: String, branch: String, organization: String, previous: Option<String>,
) -> AppResult<String> {
    cloud_patches::sync_team_activity(path, target, branch, organization, previous).await
}

#[tauri::command]
pub async fn invite_conflict_author(organization: String, email: String, token: String) -> AppResult<()> {
    cloud_patches::invite_conflict_author(&organization, &email, &cloud_patches::resolve_credential(token)?).await
}

#[tauri::command]
pub async fn withdraw_team_activity(path: String, organization: String, token: String) -> AppResult<()> {
    cloud_patches::withdraw_team_activity(path, organization, token).await
}

#[tauri::command]
pub async fn publish_team_activity(
    path: String, target: String, branch: String, organization: String, token: String,
) -> AppResult<()> {
    cloud_patches::publish_team_activity(path, target, branch, organization, token).await
}

#[tauri::command]
pub async fn cloud_team_conflicts(
    path: String, target: String, branch: String, organization: String, token: String,
) -> AppResult<Vec<cloud_patches::CloudTeamConflict>> {
    cloud_patches::cloud_team_conflicts(path, target, branch, organization, token).await
}

#[tauri::command]
pub async fn apply_cloud_patch(
    path: String,
    branch: String,
    patch: Vec<u8>,
    message: Option<String>,
    base: String,
) -> AppResult<git::PatchApplication> {
    use std::io::Write;

    if patch.is_empty() || patch.len() > crate::forge::cloud_patches::MAX_PATCH_BYTES {
        return Err(AppError::Msg("Cloud Patch is empty or exceeds its size limit".into()));
    }
    tauri::async_runtime::spawn_blocking(move || {
        let current = git::cmd::repo_git_command(&path)
            .args(["symbolic-ref", "--quiet", "HEAD"]).output()?;
        if !current.status.success() || current.stdout != format!("refs/heads/{branch}\n").as_bytes() {
            return Err(AppError::Git("The target branch changed. Open the Cloud Patch again.".into()));
        }
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(&patch)?;
        let patch_path = file.path().to_str()
            .ok_or_else(|| AppError::Msg("Could not read the temporary patch path".into()))?;
        git::apply_cloud_patch(&path, patch_path, message.as_deref(), &base)
    }).await.map_err(|error| AppError::Msg(format!("Apply patch task: {error}")))?
}

#[tauri::command]
pub async fn apply_local_patch(path: String, file: String, message: Option<String>) -> AppResult<()> {
    tauri::async_runtime::spawn_blocking(move || git::apply_local_patch(&path, &file, message.as_deref()))
        .await.map_err(|error| AppError::Msg(format!("Apply patch task: {error}")))?
}

#[tauri::command]
pub async fn write_patch_file(path: String, patch: Vec<u8>) -> AppResult<()> {
    std::fs::write(path, patch)?;
    Ok(())
}

#[tauri::command]
pub async fn commit_diff(path: String, sha: String, file: String) -> AppResult<String> {
    git::commit_diff(&path, &sha, &file)
}

#[tauri::command]
pub async fn wip_diff(path: String, file: String) -> AppResult<String> {
    git::wip_diff(&path, &file)
}

#[tauri::command]
pub async fn diff_sides(path: String, sha: String, file: String, old_path: Option<String>) -> AppResult<DiffSides> {
    git::diff_sides(&path, &sha, &file, old_path.as_deref())
}

#[tauri::command]
pub async fn file_hunks(path: String, file: String, staged: bool) -> AppResult<Vec<Hunk>> {
    git::file_hunks(&path, &file, staged)
}

#[tauri::command]
pub async fn discard_all(path: String) -> AppResult<()> {
    git::discard_all(&path)
}

#[tauri::command]
pub async fn discard_staged(path: String, files: Vec<String>) -> AppResult<()> {
    git::discard_staged(&path, &files)
}

#[tauri::command]
pub async fn has_staged_discard(path: String) -> AppResult<bool> {
    git::has_staged_discard(&path)
}

#[tauri::command]
pub async fn undo_staged_discard(path: String) -> AppResult<()> {
    git::undo_staged_discard(&path)
}

#[tauri::command]
pub async fn discard_hunk(path: String, file: String, patch: String, lines: Option<Vec<usize>>) -> AppResult<()> {
    git::discard_hunk(&path, &file, &patch, lines.as_deref())
}

#[tauri::command]
pub async fn apply_hunk(path: String, patch: String, reverse: bool) -> AppResult<()> {
    git::apply_hunk(&path, &patch, reverse)
}

#[tauri::command]
pub async fn stage(path: String, files: Vec<String>) -> AppResult<()> {
    git::stage(&path, &files)
}

#[tauri::command]
pub async fn unstage(path: String, files: Vec<String>) -> AppResult<()> {
    git::unstage(&path, &files)
}

#[tauri::command]
pub async fn ignore_and_untrack(path: String, files: Vec<String>) -> AppResult<()> {
    git::ignore_and_untrack(&path, &files)
}

#[tauri::command]
pub async fn stage_all(path: String) -> AppResult<()> {
    git::stage_all(&path)
}

#[tauri::command]
pub async fn unstage_all(path: String) -> AppResult<()> {
    git::unstage_all(&path)
}

#[tauri::command]
pub async fn commit(path: String, message: String, amend: bool) -> AppResult<()> {
    git::commit(&path, &message, amend)
}

#[tauri::command]
pub async fn list_branches(path: String) -> AppResult<Vec<String>> {
    git::list_branches(&path)
}

#[tauri::command]
pub async fn branch_list(path: String) -> AppResult<BranchList> {
    git::branch_list(&path)
}

#[tauri::command]
pub async fn checkout(
    path: String,
    refname: String,
    remote_branch: Option<String>,
    confirmed: Option<Vec<git::CheckoutSubmoduleChange>>,
    stage_submodules: Option<bool>,
) -> AppResult<Vec<git::CheckoutSubmoduleChange>> {
    if let Some(remote_branch) = remote_branch {
        return git::checkout_tracking_branch(&path, &refname, &remote_branch, confirmed.as_deref(), stage_submodules.unwrap_or(false));
    }
    git::checkout_confirmed(&path, &refname, confirmed.as_deref(), stage_submodules.unwrap_or(false))
}

#[tauri::command]
pub async fn create_branch(path: String, name: String, checkout: bool) -> AppResult<()> {
    git::create_branch(&path, &name, checkout)
}

#[tauri::command]
pub async fn fetch(path: String, remote: Option<String>) -> AppResult<()> {
    run_git_network_operation(path, move |path, credentials| git::fetch(path, remote.as_deref(), credentials)).await
}

#[tauri::command]
pub async fn pull(path: String, confirmed: Option<Vec<git::AutostashSubmodule>>)
    -> AppResult<Vec<git::AutostashSubmodule>>
{
    let changes = git::autostash_submodules(&path, "pull.autostash")?;
    if !changes.is_empty() && confirmed.as_ref() != Some(&changes) {
        return Ok(changes);
    }
    run_git_network_operation(path, git::pull).await?;
    Ok(Vec::new())
}

#[tauri::command]
pub async fn push(path: String) -> AppResult<()> {
    run_git_network_operation(path, git::push).await
}

async fn run_git_network_operation(
    path: String,
    operation: impl FnOnce(&str, &git::NetworkCredentials) -> AppResult<()> + Send + 'static,
) -> AppResult<()> {
    let credentials = git::NetworkCredentials {
        github: forge::github_oauth::git_token(&path).await?,
        gitlab: forge::gitlab_oauth::git_token(&path).await?,
        azure_devops: forge::azure_devops::git_credential(&path).await?,
    };
    tauri::async_runtime::spawn_blocking(move || operation(&path, &credentials))
        .await.map_err(|error| AppError::Msg(format!("Git operation failed: {error}")))?
}

#[tauri::command]
pub async fn merge(path: String, refname: String, fast_forward: Option<bool>,
    confirmed: Option<Vec<git::AutostashSubmodule>>,
) -> AppResult<Vec<git::AutostashSubmodule>> {
    let changes = git::autostash_submodules(&path, "merge.autostash")?;
    if !changes.is_empty() && confirmed.as_ref() != Some(&changes) {
        return Ok(changes);
    }
    if fast_forward.unwrap_or(false) {
        git::merge_fast_forward(&path, &refname)
    } else {
        git::merge(&path, &refname)
    }?;
    Ok(Vec::new())
}

#[tauri::command]
pub async fn preview_remote_merge(path: String, remote: String, into: String, automatic: Option<bool>) -> AppResult<git::MergePreview> {
    tauri::async_runtime::spawn_blocking(move || {
        if automatic.unwrap_or(false) {
            git::preview_remote_merge_automatically(&path, &remote, &into)
        } else {
            git::preview_remote_merge(&path, &remote, &into)
        }
    })
        .await.map_err(|error| AppError::Msg(format!("Merge preview task: {error}")))?
}

#[tauri::command]
pub async fn remote_merge_relation(path: String, remote: String, into: Option<String>) -> AppResult<git::RemoteMergeRelation> {
    git::remote_merge_relation(&path, &remote, into.as_deref())
}

#[tauri::command]
pub async fn preview_team_merge_conflicts(
    path: String,
    target: String,
    into: String,
    team: Vec<String>,
    branches: Option<Vec<String>>,
) -> AppResult<Vec<git::TeamMergeConflict>> {
    tauri::async_runtime::spawn_blocking(move || git::preview_team_merge_conflicts(&path, &target, &into, &team, branches.as_deref()))
        .await.map_err(|error| AppError::Msg(format!("Check team conflicts task: {error}")))?
}

#[tauri::command]
pub async fn gitkraken_organizations(token: String) -> AppResult<Vec<crate::forge::cloud_patches::GitKrakenOrganization>> {
    cloud_patches::organizations(&cloud_patches::resolve_credential(token)?).await
}

#[tauri::command]
pub async fn gitkraken_organization_members(
    org: String,
    token: String,
) -> AppResult<Vec<crate::forge::cloud_patches::OrganizationMember>> {
    cloud_patches::read_organization_members(&org, &cloud_patches::resolve_credential(token)?).await
}

#[tauri::command]
pub async fn create_branch_at(
    path: String,
    name: String,
    at: String,
    checkout: bool,
) -> AppResult<()> {
    git::create_branch_at(&path, &name, &at, checkout)
}

#[tauri::command]
pub async fn branch_delete(path: String, name: String, force: bool) -> AppResult<()> {
    git::branch_delete(&path, &name, force)
}

#[tauri::command]
pub async fn branch_rename(path: String, old: String, new: String) -> AppResult<()> {
    git::branch_rename(&path, &old, &new)
}

#[tauri::command]
pub async fn tag_create(path: String, name: String, at: String) -> AppResult<()> {
    git::tag_create(&path, &name, &at)
}

#[tauri::command]
pub async fn tag_delete(path: String, name: String) -> AppResult<()> {
    git::tag_delete(&path, &name)
}

#[tauri::command]
pub async fn resolve_conflict(path: String, file: String, ours: bool) -> AppResult<Option<RepoStatus>> {
    git::resolve_side(&path, &file, ours)?;
    Ok(git::file_status(&path, &file).ok())
}

#[tauri::command]
pub async fn mark_conflict_resolved(path: String, file: String) -> AppResult<Option<RepoStatus>> {
    git::stage(&path, std::slice::from_ref(&file))?;
    Ok(git::file_status(&path, &file).ok())
}

#[tauri::command]
pub async fn launch_difftool(path: String, file: String, staged: Option<bool>) -> AppResult<()> {
    tauri::async_runtime::spawn_blocking(move || git::launch_difftool(&path, &file, staged.unwrap_or_default()))
        .await.map_err(|error| AppError::Msg(format!("Diff tool task: {error}")))?
}

#[tauri::command]
pub async fn launch_mergetool(path: String, file: String) -> AppResult<()> {
    tauri::async_runtime::spawn_blocking(move || git::launch_mergetool(&path, &file))
        .await.map_err(|error| AppError::Msg(format!("Merge tool task: {error}")))?
}

#[tauri::command]
pub async fn conflict_content(path: String, file: String) -> AppResult<String> {
    git::conflict_content(&path, &file)
}

#[tauri::command]
pub async fn write_resolution(path: String, file: String, content: String, expected: Option<String>) -> AppResult<Option<RepoStatus>> {
    if let Some(expected) = expected {
        if git::conflict_content(&path, &file)? != expected {
            return Err(AppError::Git("The conflicted file changed. Reopen it before saving a resolution".into()));
        }
    }
    git::write_resolution(&path, &file, &content)?;
    Ok(git::file_status(&path, &file).ok())
}

#[tauri::command]
pub async fn merge_continue(path: String) -> AppResult<()> {
    git::merge_continue(&path)
}

#[tauri::command]
pub async fn merge_abort(path: String) -> AppResult<()> {
    git::merge_abort(&path)
}

#[tauri::command]
pub async fn remote_list(path: String) -> AppResult<Vec<Remote>> {
    git::remote_list(&path)
}

#[tauri::command]
pub async fn remote_add(path: String, name: String, url: String) -> AppResult<()> {
    git::remote_add(&path, &name, &url)
}

#[tauri::command]
pub async fn remote_remove(path: String, name: String) -> AppResult<()> {
    git::remote_remove(&path, &name)
}

#[tauri::command]
pub async fn remote_rename(path: String, old: String, new: String) -> AppResult<()> {
    git::remote_rename(&path, &old, &new)
}

#[tauri::command]
pub async fn remote_set_url(path: String, name: String, url: String, expected: Option<String>, push: Option<bool>) -> AppResult<()> {
    git::remote_set_url(&path, &name, &url, expected.as_deref(), push.unwrap_or_default())
}

#[tauri::command]
pub async fn cherry_pick(path: String, sha: String, no_commit: Option<bool>) -> AppResult<()> {
    if no_commit.unwrap_or(false) {
        return git::apply_without_commit(&path, &sha, "cherry-pick");
    }
    git::cherry_pick(&path, &sha)
}

#[tauri::command]
pub async fn revert(path: String, sha: String, no_commit: Option<bool>) -> AppResult<()> {
    if no_commit.unwrap_or(false) {
        return git::apply_without_commit(&path, &sha, "revert");
    }
    git::revert(&path, &sha)
}

#[tauri::command]
pub async fn reset(path: String, target: String, mode: String) -> AppResult<()> {
    git::reset(&path, &target, &mode)
}

#[tauri::command]
pub async fn sequencer_continue(path: String, kind: String, stage_submodules: Option<Vec<String>>) -> AppResult<()> {
    if let Some(files) = stage_submodules {
        return git::stage_submodules_and_continue(&path, &kind, files);
    }
    git::sequencer_continue(&path, &kind)
}

#[tauri::command]
pub async fn sequencer_abort(path: String, kind: String) -> AppResult<()> {
    git::sequencer_abort(&path, &kind)
}

#[tauri::command]
pub async fn rebase(path: String, onto: String, confirmed: Option<Vec<git::AutostashSubmodule>>)
    -> AppResult<Vec<git::AutostashSubmodule>>
{
    let changes = git::autostash_submodules(&path, "rebase.autostash")?;
    if !changes.is_empty() && confirmed.as_ref() != Some(&changes) {
        return Ok(changes);
    }
    git::rebase(&path, &onto)?;
    Ok(Vec::new())
}

#[tauri::command]
pub async fn rebase_continue(path: String) -> AppResult<()> {
    if git::stack_rebase_pending(&path)? {
        git::continue_stack_rebase(&path).map(|_| ())
    } else {
        git::rebase_continue(&path)
    }
}

#[tauri::command]
pub async fn rebase_abort(path: String) -> AppResult<()> {
    if git::stack_rebase_pending(&path)? {
        git::abort_stack_rebase(&path)
    } else {
        git::rebase_abort(&path)
    }
}

#[tauri::command]
pub async fn rebase_stack(
    path: String, base: String, branches: Vec<String>, parents: Vec<String>,
    pulls: Vec<i64>, remote_heads: Vec<Option<String>>,
) -> AppResult<bool> {
    Ok(git::rebase_stack(&path, &base, &branches, &parents, &pulls, &remote_heads)?.is_some())
}

#[tauri::command]
pub async fn stack_receipt(path: String, pull: i64) -> AppResult<Option<git::StackReceipt>> {
    git::stack_receipt(&path, pull)
}

#[tauri::command]
pub async fn push_stack(path: String, pull: i64) -> AppResult<()> {
    let credentials = git::NetworkCredentials {
        github: forge::github_oauth::git_token(&path).await?,
        ..Default::default()
    };
    tauri::async_runtime::spawn_blocking(move || git::push_stack_receipt(&path, pull, &credentials))
        .await.map_err(|error| AppError::Msg(format!("Stack push failed: {error}")))?
}

#[tauri::command]
pub async fn undo_stack_rebase(path: String, pull: i64) -> AppResult<()> {
    git::undo_stack_receipt(&path, pull)
}

#[tauri::command]
pub async fn rebase_todo_commits(path: String, base: String) -> AppResult<Vec<RebaseCommit>> {
    git::rebase_todo_commits(&path, &base)
}

#[tauri::command]
pub async fn rebase_interactive(path: String, base: String, todo: String) -> AppResult<()> {
    git::rebase_interactive(&path, &base, &todo)
}

#[tauri::command]
pub fn detect_agents() -> Vec<AgentInfo> {
    agents::detect_agents()
}

#[tauri::command]
pub async fn validate_agent_branch(path: String, branch: String) -> AppResult<git::NewWorktreeBranch> {
    git::validate_new_worktree_branch(&path, &branch)
}

#[tauri::command]
pub fn new_agent_session(
    app: AppHandle,
    supervisor: State<Supervisor>,
    path: String,
    agent_id: String,
    branch: String,
    base: Option<String>,
    prompt: Option<String>,
) -> AppResult<AgentSession> {
    let agent = if agent_id == agents::SHELL_AGENT_ID {
        agents::shell_agent()
    } else {
        available_agent(&agent_id)?
    };
    let prompt_args = agents::initial_prompt_args(&agent.id, prompt)?;
    match git::validate_new_worktree_branch(&path, &branch)? {
        git::NewWorktreeBranch::Available => {}
        git::NewWorktreeBranch::Invalid => return Err(AppError::Git("Enter a valid branch name".into())),
        git::NewWorktreeBranch::Exists => return Err(AppError::Git("The branch name conflicts with an existing local branch".into())),
        git::NewWorktreeBranch::Occupied => return Err(AppError::Git("The worktree folder already exists".into())),
    }
    let worktree = git::worktree_add(&path, &branch, true, base.as_deref())?;
    let worktree = git::existing_worktree(&path, &worktree)?;
    let db = app.state::<Db>();
    start_agent(&app, &supervisor, &db, agent, &branch, &worktree.path, prompt_args, true)
}

#[tauri::command]
pub fn agent_session_in_worktree(
    app: AppHandle,
    supervisor: State<Supervisor>,
    db: State<Db>,
    path: String,
    worktree_path: String,
    agent_id: String,
) -> AppResult<AgentSession> {
    let agent = available_agent(&agent_id)?;
    let worktree = git::existing_worktree(&path, &worktree_path)?;
    let branch = worktree.branch.as_deref().unwrap_or(&worktree.head);
    start_agent(&app, &supervisor, &db, agent, branch, &worktree.path, Vec::new(), false)
}

fn available_agent(agent_id: &str) -> AppResult<AgentInfo> {
    agents::detect_agents()
        .into_iter()
        .find(|a| a.id == agent_id && a.available)
        .ok_or_else(|| AppError::Msg(format!("agent '{agent_id}' not available")))
}

#[allow(clippy::too_many_arguments)]
fn start_agent(
    app: &AppHandle,
    supervisor: &Supervisor,
    db: &Db,
    agent: AgentInfo,
    branch: &str,
    worktree: &str,
    prompt_args: Vec<String>,
    initialize_worktree: bool,
) -> AppResult<AgentSession> {
    let known = db.registered_paths()?;
    let worktree = std::fs::canonicalize(worktree)
        .ok()
        .and_then(|canonical| known.get(&canonical))
        .map_or(worktree, String::as_str);
    let command = agent.path.clone().unwrap_or_else(|| agent.command.clone());
    let mut args: Vec<String> = Vec::new();
    let mut status_file: Option<String> = None;
    let mut hook_directory = None;
    let mut opencode_config = None;
    let copilot_permissions = agent.id == "copilot"
        && db.get_setting(supervisor::COPILOT_PERMISSION_SETTING)?.as_deref() == Some("1");
    let mut permission_actions = copilot_permissions;
    if agent.id == "claude"
        && db.get_setting(supervisor::CLAUDE_STATUS_SETTING)?.as_deref() == Some("1")
    {
        let directory = tempfile::Builder::new().prefix("gitmage-agent-").tempdir()?;
        let sf = directory.path().join("status").to_string_lossy().into_owned();
        let settings = directory.path().join("settings.json");
        std::fs::write(&settings, supervisor::claude_hooks_settings().to_string())?;
        args.extend(["--settings".into(), settings.to_string_lossy().into_owned()]);
        status_file = Some(sf);
        hook_directory = Some(directory);
    } else if agent.id == "codex"
        && db.get_setting(supervisor::CODEX_STATUS_SETTING)?.as_deref() == Some("1")
    {
        let directory = tempfile::Builder::new().prefix("gitmage-agent-").tempdir()?;
        status_file = Some(directory.path().join("status").to_string_lossy().into_owned());
        permission_actions = true;
        args = supervisor::codex_status_args(permission_actions);
        hook_directory = Some(directory);
    } else if agent.id == "opencode"
        && db.get_setting(supervisor::OPENCODE_STATUS_SETTING)?.as_deref() == Some("1")
    {
        let directory = tempfile::Builder::new().prefix("gitmage-agent-").tempdir()?;
        let major = agents::opencode_major_version(&command)?;
        let inline = std::env::var("OPENCODE_CONFIG_CONTENT").ok();
        opencode_config = Some(supervisor::opencode_status_config(directory.path(), inline.as_deref(), major)?);
        status_file = Some(directory.path().join("status").to_string_lossy().into_owned());
        hook_directory = Some(directory);
    } else if agent.id == "copilot"
        && (copilot_permissions
            || db.get_setting(supervisor::COPILOT_STATUS_SETTING)?.as_deref() == Some("1"))
    {
        let directory = tempfile::Builder::new().prefix("gitmage-agent-").tempdir()?;
        supervisor::write_copilot_status_plugin(directory.path(), copilot_permissions)?;
        status_file = Some(directory.path().join("status").to_string_lossy().into_owned());
        args = vec![format!("--plugin-dir={}", directory.path().display())];
        hook_directory = Some(directory);
    }

    if agent.id == agents::SHELL_AGENT_ID {
        args.extend(crate::terminal::shell_arguments(&command));
    }
    args.extend(prompt_args);

    // Optional setup commands (Preferences > Agents): run them in the new worktree
    // before the agent by wrapping the spawn in a shell script that execs the agent.
    let setup = if initialize_worktree {
        db.get_setting("agent.setup")?.unwrap_or_default()
    } else {
        String::new()
    };
    let (command, args) = agents::with_setup(command, args, &setup, &mut hook_directory)?;

    let session = supervisor.start(
        app,
        &agent.id,
        &agent.name,
        &command,
        &args,
        branch,
        worktree,
        status_file.as_deref(),
        permission_actions,
        opencode_config,
        hook_directory,
    )?;

    // Persist so the session is still listed after an app restart.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let _ = db.save_session(&session, now);
    Ok(session)
}

#[tauri::command]
pub fn get_setting(db: State<Db>, key: String) -> AppResult<Option<String>> {
    db.get_setting(&key)
}

#[tauri::command]
pub fn set_setting(db: State<Db>, key: String, value: String) -> AppResult<()> {
    if key == git::cmd::GIT_EXECUTABLE_SETTING {
        let value = value.trim();
        git::cmd::validate_git_executable(value)?;
        db.set_setting(&key, value)?;
        git::cmd::set_git_executable(value);
        Ok(())
    } else if key == forge::bitbucket_ssh::IDENTITY_SETTING {
        let value = value.trim();
        forge::bitbucket_ssh::validate_identity(value)?;
        db.set_setting(&key, value)?;
        forge::bitbucket_ssh::set_identity(value);
        Ok(())
    } else {
        db.set_setting(&key, &value)
    }
}

#[tauri::command]
pub fn agent_write(supervisor: State<Supervisor>, id: String, data: String) -> AppResult<()> {
    supervisor.write(&id, &data)
}

#[tauri::command]
pub fn agent_pending_permissions(supervisor: State<Supervisor>) -> Vec<crate::agent_permissions::PermissionRequest> {
    supervisor.pending_permissions()
}

#[tauri::command]
pub fn agent_respond_permission(
    supervisor: State<Supervisor>,
    session_id: String,
    request_id: String,
    fingerprint: String,
    decision: crate::agent_permissions::PermissionDecision,
) -> AppResult<()> {
    supervisor.respond_permission(&session_id, &request_id, &fingerprint, decision)
}

#[tauri::command]
pub fn agent_resize(
    supervisor: State<Supervisor>,
    id: String,
    rows: u16,
    cols: u16,
) -> AppResult<()> {
    supervisor.resize(&id, rows, cols)
}

#[tauri::command]
pub fn agent_kill(supervisor: State<Supervisor>, db: State<Db>, id: String) -> AppResult<()> {
    supervisor.kill(&id)?;
    // Killing (or removing an already-exited entry) drops it from persistence.
    let _ = db.delete_session(&id);
    Ok(())
}

#[tauri::command]
pub fn agent_sessions(supervisor: State<Supervisor>, db: State<Db>) -> AppResult<Vec<AgentSession>> {
    let live = supervisor.list();
    let live_ids: std::collections::HashSet<String> = live.iter().map(|s| s.id.clone()).collect();
    let mut out = live;
    // Persisted sessions not currently running (e.g. after a restart) → exited.
    for s in db.list_sessions()? {
        if !live_ids.contains(&s.id) {
            out.push(s);
        }
    }
    if !out.is_empty() {
        let known = db.registered_paths()?;
        for session in &mut out {
            if let Some(registered) = std::fs::canonicalize(&session.worktree_path)
                .ok()
                .and_then(|canonical| known.get(&canonical))
            {
                session.worktree_path.clone_from(registered);
            }
        }
    }
    Ok(out)
}

#[tauri::command]
pub fn agent_buffer(supervisor: State<Supervisor>, id: String) -> crate::terminal::TerminalBuffer {
    supervisor.buffer(&id)
}

#[tauri::command]
pub fn terminal_open(
    terminals: State<Terminals>,
    app: AppHandle,
    cwd: String,
    title: String,
) -> AppResult<TermSession> {
    terminals.open(&app, &cwd, &title)
}

#[tauri::command]
pub fn terminal_write(terminals: State<Terminals>, id: String, data: String) -> AppResult<()> {
    terminals.write(&id, &data)
}

#[tauri::command]
pub fn terminal_resize(
    terminals: State<Terminals>,
    id: String,
    rows: u16,
    cols: u16,
) -> AppResult<()> {
    terminals.resize(&id, rows, cols)
}

#[tauri::command]
pub fn terminal_kill(terminals: State<Terminals>, id: String) -> AppResult<()> {
    terminals.kill(&id)
}

#[tauri::command]
pub fn terminal_list(terminals: State<Terminals>) -> Vec<TermSession> {
    terminals.list()
}

#[tauri::command]
pub fn terminal_buffer(terminals: State<Terminals>, id: String) -> crate::terminal::TerminalBuffer {
    terminals.buffer(&id)
}

#[tauri::command]
pub async fn submodule_list(path: String) -> AppResult<Vec<Submodule>> {
    git::submodule_list(&path)
}

#[tauri::command]
pub async fn submodule_update(path: String, sub: Option<String>, init: bool) -> AppResult<()> {
    git::submodule_update(&path, sub.as_deref(), init)
}

#[tauri::command]
pub async fn submodule_sync(path: String) -> AppResult<()> {
    git::submodule_sync(&path)
}

#[tauri::command]
pub async fn lfs_status(path: String) -> AppResult<LfsStatus> {
    git::lfs_status(&path)
}

#[tauri::command]
pub async fn lfs_pull(path: String) -> AppResult<()> {
    run_git_network_operation(path, git::lfs_pull).await
}

#[tauri::command]
pub async fn lfs_track(path: String, pattern: String) -> AppResult<()> {
    git::lfs_track(&path, &pattern)
}

#[tauri::command]
pub async fn lfs_lock(path: String, file: String) -> AppResult<()> {
    git::lfs_lock(&path, &file)
}

#[tauri::command]
pub async fn lfs_unlock(path: String, file: String) -> AppResult<()> {
    git::lfs_unlock(&path, &file)
}

#[tauri::command]
pub async fn signing_config(path: String) -> AppResult<SigningConfig> {
    git::signing_config(&path)
}

#[tauri::command]
pub async fn set_signing(
    path: String,
    sign: bool,
    format: String,
    key: String,
) -> AppResult<()> {
    git::set_signing(&path, sign, &format, &key)
}

#[tauri::command]
pub async fn gitflow_status(path: String) -> AppResult<GitflowConfig> {
    git::gitflow_status(&path)
}

#[tauri::command]
pub async fn gitflow_init(path: String) -> AppResult<()> {
    git::gitflow_init(&path)
}

#[tauri::command]
pub async fn gitflow_start(path: String, kind: String, name: String) -> AppResult<()> {
    git::gitflow_start(&path, &kind, &name)
}

#[tauri::command]
pub async fn gitflow_set_update_submodules(path: String, enabled: bool) -> AppResult<()> {
    git::gitflow_set_update_submodules(&path, enabled)
}

#[tauri::command]
pub async fn gitflow_finish(path: String, kind: String, name: String, rebase: Option<bool>) -> AppResult<()> {
    if kind == "feature" && rebase == Some(true) {
        git::gitflow_finish_rebased_feature(&path, &name)
    } else {
        git::gitflow_finish(&path, &kind, &name)
    }
}

#[tauri::command]
pub fn bitbucket_personal_connected() -> AppResult<bool> {
    forge::bitbucket::connected()
}

#[tauri::command]
pub async fn bitbucket_personal_connect(token: String) -> AppResult<()> {
    forge::bitbucket::connect(&token).await
}

#[tauri::command]
pub fn bitbucket_personal_disconnect() -> AppResult<()> {
    forge::bitbucket::disconnect()
}

#[tauri::command]
pub async fn bitbucket_clone_repositories() -> AppResult<forge::bitbucket::CloneRepositories> {
    forge::bitbucket::clone_repositories().await
}

#[tauri::command]
pub async fn bitbucket_my_pulls() -> AppResult<forge::bitbucket::MyPullRequests> {
    forge::bitbucket::my_pulls().await
}

#[tauri::command]
pub async fn forge_detect(path: String) -> AppResult<ForgeInfo> {
    Ok(forge::detect(&path))
}

#[tauri::command]
pub async fn forge_set_token(path: String, provider: String, host: String, token: String) -> AppResult<()> {
    let provider = Provider::from_key(&provider).ok_or_else(|| AppError::Msg("unknown provider".into()))?;
    if provider == Provider::GitHub && !host.eq_ignore_ascii_case("github.com") {
        return forge::connect_enterprise(&path, &host, &token).await;
    }
    let repo = forge::require_ref(&path)?;
    if repo.provider != provider || !repo.host.eq_ignore_ascii_case(&host) {
        return Err(AppError::Msg("The repository remote changed during sign-in".into()));
    }
    let _guard = if provider == Provider::GitHub {
        let guard = forge::github_oauth::CREDENTIAL_LOCK.lock().await;
        forge::github_oauth::cancel_pending().await;
        guard
    } else {
        forge::gitlab_oauth::CREDENTIAL_LOCK.lock().await
    };
    forge::set_token(provider, &token)
}

#[tauri::command]
pub async fn forge_github_device_begin(path: String, client_id: String) -> AppResult<forge::github_oauth::DevicePrompt> {
    forge::github_oauth::begin(path, client_id).await
}

#[tauri::command]
pub async fn forge_github_device_poll(id: String) -> AppResult<bool> {
    forge::github_oauth::poll(&id).await
}

#[tauri::command]
pub async fn forge_github_device_cancel(id: String) {
    forge::github_oauth::cancel(&id).await;
}

#[tauri::command]
pub async fn forge_gitlab_oauth_connect(path: String, client_id: String) -> AppResult<()> {
    forge::gitlab_oauth::connect(client_id, path).await
}

#[tauri::command]
pub async fn forge_clear_token(path: String, host: String) -> AppResult<()> {
    let repo = forge::require_ref(&path)?;
    if !repo.host.eq_ignore_ascii_case(&host) {
        return Err(AppError::Msg("The repository remote changed".into()));
    }
    let _guard = if repo.provider == Provider::GitHub && repo.host == "github.com" {
        let guard = forge::github_oauth::CREDENTIAL_LOCK.lock().await;
        forge::github_oauth::cancel_pending().await;
        guard
    } else {
        forge::gitlab_oauth::CREDENTIAL_LOCK.lock().await
    };
    forge::clear_repo_token(&repo)
}

async fn forge_token(rr: &forge::RepoRef) -> AppResult<String> {
    let token = if rr.provider == Provider::GitLab && rr.host == "gitlab.com" {
        forge::gitlab_oauth::api_token().await?
    } else if rr.provider == Provider::GitHub && rr.host == "github.com" {
        forge::github_oauth::api_token(None).await?
    } else {
        forge::repo_token(rr)
    };
    token
        .ok_or_else(|| AppError::Msg("no token for this provider — add one in the forge panel".into()))
}

#[tauri::command]
pub fn azure_devops_connected() -> AppResult<bool> {
    forge::azure_devops::connected()
}

#[tauri::command]
pub async fn azure_devops_begin(client_id: String) -> AppResult<forge::azure_devops::DevicePrompt> {
    forge::azure_devops::begin(client_id).await
}

#[tauri::command]
pub async fn azure_devops_poll(id: String) -> AppResult<bool> {
    forge::azure_devops::poll(&id).await
}

#[tauri::command]
pub async fn azure_devops_cancel(id: String) {
    forge::azure_devops::cancel(&id).await;
}

#[tauri::command]
pub async fn azure_devops_disconnect() -> AppResult<()> {
    forge::azure_devops::disconnect().await
}

#[tauri::command]
pub async fn azure_devops_organizations() -> AppResult<Vec<String>> {
    forge::azure_devops::organizations().await
}

#[tauri::command]
pub async fn azure_devops_repositories(organization: String) -> AppResult<Vec<forge::azure_devops::Repository>> {
    forge::azure_devops::repositories(&organization).await
}

#[tauri::command]
pub async fn azure_devops_pull_requests(
    organization: String,
    repository: String,
    status: forge::azure_devops::pulls::PullStatus,
    skip: u32,
) -> AppResult<forge::azure_devops::pulls::PullPage> {
    forge::azure_devops::pulls::list(&organization, &repository, status, skip).await
}

#[tauri::command]
pub async fn azure_devops_pull_details(
    organization: String,
    repository: String,
    number: u32,
) -> AppResult<forge::azure_devops::pulls::PullDetails> {
    forge::azure_devops::pulls::details(&organization, &repository, number).await
}

#[tauri::command]
pub async fn azure_devops_file_diff(
    organization: String,
    repository: String,
    number: u32,
    iteration: u32,
    change: forge::azure_devops::pulls::FileChange,
) -> AppResult<forge::azure_devops::pulls::FileDiff> {
    forge::azure_devops::pulls::file_diff(&organization, &repository, number, iteration, change).await
}

#[tauri::command]
pub fn jira_connection() -> AppResult<Option<forge::jira::JiraConnection>> {
    forge::jira::connection_info()
}

#[tauri::command]
pub async fn jira_connect(
    site: String,
    email: String,
    token: String,
    deployment: Option<forge::jira::Deployment>,
) -> AppResult<forge::jira::JiraConnection> {
    forge::jira::connect(&site, &email, &token, deployment.unwrap_or_default()).await
}

#[tauri::command]
pub fn jira_disconnect() -> AppResult<()> {
    forge::jira::disconnect()
}

#[tauri::command]
pub async fn jira_projects() -> AppResult<Vec<forge::jira::JiraProject>> {
    forge::jira::projects().await
}

#[tauri::command]
pub async fn jira_issues(project: String, next_page_token: Option<String>) -> AppResult<forge::jira::JiraIssues> {
    forge::jira::issues(&project, next_page_token).await
}

#[tauri::command]
pub async fn github_generate_ssh_key(app: AppHandle) -> AppResult<forge::ssh::SshKey> {
    let directory = app.path().app_data_dir().map_err(|error| AppError::Msg(error.to_string()))?;
    tauri::async_runtime::spawn_blocking(move || forge::ssh::generate(&directory))
        .await.map_err(|error| AppError::Msg(format!("Could not generate an SSH key: {error}")))?
}

#[tauri::command]
pub async fn github_upload_ssh_key(title: String, public_key: String) -> AppResult<()> {
    let token = forge::github_oauth::api_token(None).await?
        .ok_or_else(|| AppError::Msg("Connect a GitHub access token first".into()))?;
    match forge::ssh::upload(&token, &title, &public_key).await {
        Err(AppError::ForgeUnauthorized) => {
            // A 401 rejects the write before a key can be created.
            let updated = forge::github_oauth::api_token(Some(&token)).await?
                .ok_or(AppError::ForgeUnauthorized)?;
            forge::ssh::upload(&updated, &title, &public_key).await
        }
        result => result,
    }
}

#[tauri::command]
pub async fn github_list_clone_repositories() -> AppResult<Option<Vec<forge::HostedCloneRepository>>> {
    let Some(token) = forge::github_oauth::api_token(None).await? else {
        return Ok(None);
    };
    let repositories = match forge::github_clone_repositories(&token).await {
        Err(AppError::ForgeUnauthorized) => {
            let updated = forge::github_oauth::api_token(Some(&token)).await?
                .ok_or(AppError::ForgeUnauthorized)?;
            forge::github_clone_repositories(&updated).await?
        }
        result => result?,
    };
    Ok(Some(repositories))
}

#[tauri::command]
pub async fn gitlab_list_clone_repositories() -> AppResult<Option<Vec<forge::HostedCloneRepository>>> {
    let Some(token) = forge::gitlab_oauth::api_token().await? else {
        return Ok(None);
    };
    let repositories = match forge::gitlab_clone_repositories(&token).await {
        Err(AppError::ForgeUnauthorized) => {
            let updated = forge::gitlab_oauth::recover_api_token(&token).await?
                .ok_or(AppError::ForgeUnauthorized)?;
            forge::gitlab_clone_repositories(&updated).await?
        }
        result => result?,
    };
    Ok(Some(repositories))
}

#[tauri::command]
pub async fn forge_pulls(path: String) -> AppResult<Vec<ForgePull>> {
    let rr = &forge::require_ref(&path)?;
    with_forge_read_token(rr, |token| async move { forge::fetch_pulls(rr, &token).await }).await
}

#[tauri::command]
pub async fn forge_pull_fields(path: String, number: i64) -> AppResult<forge::PullFields> {
    let rr = &forge::require_ref(&path)?;
    with_forge_read_token(rr, |token| async move { forge::fetch_pull_fields(rr, &token, number).await }).await
}

#[tauri::command]
pub async fn forge_pull_field_options(path: String, field: forge::PullField) -> AppResult<Vec<forge::PullFieldOption>> {
    let rr = &forge::require_ref(&path)?;
    with_forge_read_token(rr, |token| async move { forge::fetch_pull_field_options(rr, &token, field).await }).await
}

#[tauri::command]
pub async fn forge_change_pull_field(
    path: String, number: i64, field: forge::PullField, value: String, add: bool,
) -> AppResult<()> {
    let rr = forge::require_ref(&path)?;
    forge::change_pull_field(&rr, &forge_token(&rr).await?, number, field, &value, add).await
}

#[tauri::command]
pub async fn github_fetch_pull_head(path: String, repository: String, number: i64, sha: String) -> AppResult<()> {
    let remote = forge::require_ref(&path)?;
    if remote.provider != Provider::GitHub || !remote.full_path().eq_ignore_ascii_case(&repository) {
        return Err(AppError::Msg("The repository remote changed. Reopen the pull request".into()));
    }
    let credentials = git::NetworkCredentials {
        github: forge::github_oauth::git_token(&path).await?,
        ..Default::default()
    };
    tauri::async_runtime::spawn_blocking(move || {
        if forge::require_ref(&path)? != remote {
            return Err(AppError::Msg("The repository remote changed. Reopen the pull request".into()));
        }
        let name = forge::primary_remote_name(&path)
            .ok_or_else(|| AppError::Msg("Could not locate the pull request repository's Git remote".into()))?;
        git::fetch_pull_head(&path, &name, number, &sha, &credentials)
    }).await.map_err(|error| AppError::Msg(format!("Could not fetch the pull request: {error}")))?
}

#[tauri::command]
pub async fn github_checkout_pull_head(
    path: String, repository: String, number: i64, sha: String, branch: String,
    confirmed: Option<Vec<git::CheckoutSubmoduleChange>>,
    stage_submodules: Option<bool>,
) -> AppResult<Vec<git::CheckoutSubmoduleChange>> {
    let remote = forge::require_ref(&path)?;
    if remote.provider != Provider::GitHub || !remote.full_path().eq_ignore_ascii_case(&repository) {
        return Err(AppError::Msg("The repository remote changed. Reopen the pull request".into()));
    }
    git::checkout_pull_head(&path, number, &sha, &branch, confirmed.as_deref(), stage_submodules.unwrap_or(false))
}

#[tauri::command]
pub async fn forge_pull_merge_options(path: String, number: i64) -> AppResult<forge::PullMergeOptions> {
    let rr = &forge::require_ref(&path)?;
    with_forge_read_token(rr, |token| async move { forge::fetch_pull_merge_options(rr, &token, number).await }).await
}

#[tauri::command]
pub async fn forge_merge_pull(
    path: String,
    number: i64,
    expected: forge::PullMergeTarget,
    method: forge::PullMergeMethod,
) -> AppResult<()> {
    let rr = forge::require_ref(&path)?;
    forge::merge_pull(&rr, &forge_token(&rr).await?, number, expected, method).await
}

#[tauri::command]
pub async fn forge_pull_diff(path: String, number: i64) -> AppResult<forge::PullDiff> {
    let repo = &forge::require_ref(&path)?;
    let result = with_forge_read_token(repo, |token| async move {
        forge::fetch_pull_diff(repo, &token, number).await
    }).await?;
    if &forge::require_ref(&path)? != repo {
        return Err(AppError::Msg("The repository remote changed. Reopen the pull request".into()));
    }
    match result {
        forge::PullDiffSource::GitHub(diff) => Ok(diff),
        forge::PullDiffSource::Git(revision) => {
            let repo = repo.clone();
            let credentials = git::NetworkCredentials {
                github: forge::github_oauth::git_token(&path).await?,
                ..Default::default()
            };
            tauri::async_runtime::spawn_blocking(move || {
                if forge::require_ref(&path)? != repo {
                    return Err(AppError::Msg("The repository remote changed. Reopen the pull request".into()));
                }
                let remote = forge::primary_remote_name(&path)
                    .ok_or_else(|| AppError::Msg("Add the GitHub pull request repository as a remote to load its diff".into()))?;
                let text = git::diff_pull_commits(&path, &remote, number, &revision.base, &revision.head, &credentials)?;
                Ok(forge::PullDiff { text, pull: revision.pull })
            }).await.map_err(|error| AppError::Msg(format!("Could not load pull request diff: {error}")))?
        }
    }
}

#[tauri::command]
pub async fn forge_issues(path: String) -> AppResult<Vec<ForgeIssue>> {
    let rr = &forge::require_ref(&path)?;
    with_forge_read_token(rr, |token| async move { forge::fetch_issues(rr, &token).await }).await
}

async fn with_forge_read_token<T, F: std::future::Future<Output = AppResult<T>>>(
    repo: &forge::RepoRef,
    read: impl Fn(String) -> F,
) -> AppResult<T> {
    let token = forge_token(repo).await?;
    let result = read(token.clone()).await;
    if matches!(result, Err(AppError::ForgeUnauthorized)) {
        let replacement = match (repo.provider, repo.host.as_str()) {
            (Provider::GitLab, "gitlab.com") => forge::gitlab_oauth::recover_api_token(&token).await?,
            (Provider::GitHub, "github.com") => forge::github_oauth::api_token(Some(&token)).await?,
            _ => None,
        };
        if let Some(replacement) = replacement {
            return read(replacement).await;
        }
    }
    result
}

#[tauri::command]
pub fn ai_azure_resource() -> AppResult<Option<crate::ai::cloud::azure::AzureResource>> {
    crate::ai::cloud::azure::resource()
}

#[tauri::command]
pub fn ai_save_azure_resource(endpoint: String, deployment: String, key: String) -> AppResult<()> {
    crate::ai::cloud::azure::save(&endpoint, &deployment, &key)
}

#[tauri::command]
pub async fn ai_cloud_models(provider: crate::ai::cloud::Provider) -> AppResult<Vec<String>> {
    crate::ai::cloud::models(provider).await
}

#[tauri::command]
pub fn ai_key_managed(provider: crate::ai::cloud::Provider) -> AppResult<bool> {
    crate::ai::cloud::key_managed(provider)
}

#[tauri::command]
pub fn ai_key_configured(provider: crate::ai::cloud::Provider) -> AppResult<bool> {
    crate::ai::cloud::key_configured(provider)
}

#[tauri::command]
pub async fn ai_save_key(provider: crate::ai::cloud::Provider, key: String) -> AppResult<()> {
    crate::ai::cloud::save_key(provider, &key).await
}

#[tauri::command]
pub fn ai_clear_key(provider: crate::ai::cloud::Provider) -> AppResult<()> {
    crate::ai::cloud::clear_key(provider)
}

#[tauri::command]
pub async fn ai_models() -> AppResult<Vec<String>> {
    crate::ai::models().await
}

#[tauri::command]
pub async fn apply_commit_plan(path: String, approval: crate::ai::CommitPlanApproval) -> AppResult<Vec<String>> {
    crate::ai::apply_commit_plan(&path, approval)
}

#[tauri::command]
pub async fn ai_history_plan(
    path: String,
    model: String,
    commits: Vec<String>,
    progress: tauri::ipc::Channel<crate::ai::PlanProgress>,
) -> AppResult<crate::ai::CommitPlan> {
    crate::ai::plan_history(path, model, commits, |stage| { let _ = progress.send(stage); }).await
}

#[tauri::command]
pub async fn ai_commit_plan(
    path: String,
    model: String,
    progress: tauri::ipc::Channel<crate::ai::PlanProgress>,
) -> AppResult<crate::ai::CommitPlan> {
    crate::ai::plan_commits(path, model, |stage| { let _ = progress.send(stage); }).await
}

#[tauri::command]
pub async fn ai_commit_draft(path: String, model: String) -> AppResult<String> {
    crate::ai::draft_commit(path, model).await
}

#[tauri::command]
pub async fn ai_conflict_draft(block: crate::ai::ConflictBlock, model: String) -> AppResult<Vec<String>> {
    crate::ai::draft_conflict(block, &model).await
}

#[tauri::command]
pub async fn ai_pull_draft(path: String, source: String, target: String, model: String) -> AppResult<crate::ai::PullDraft> {
    crate::ai::draft_pull(path, source, target, model).await
}

// ---- connection credentials (enter passwords for SSH/HTTPS) --------------

/// Host, scheme, and stored-credential state for the repo's remote — everything
/// the credentials UI needs, without exposing any secret.
#[tauri::command]
pub async fn connection_info(path: String) -> AppResult<ConnectionInfo> {
    let mut info = ConnectionInfo::default();
    if let Some((host, scheme)) = forge::remote_host_scheme(&path) {
        if let Some(user) = crate::creds::https_username(&host) {
            info.has_https_cred = true;
            info.https_username = user;
        }
        if scheme == "ssh" {
            if let Some(key) = git::ssh_key_from_config(&path) {
                info.has_ssh_passphrase = crate::creds::has_ssh_passphrase(&key);
                info.ssh_key = key;
            }
        }
        info.host = host;
        info.scheme = scheme;
    }
    Ok(info)
}

/// Store an HTTPS username/password for `host` in the OS keychain.
#[tauri::command]
pub async fn cred_set_https(host: String, username: String, password: String) -> AppResult<()> {
    crate::creds::set_https(&host, &username, &password)
}

#[tauri::command]
pub async fn cred_clear_https(host: String) -> AppResult<()> {
    crate::creds::clear_https(&host)
}

/// Store the passphrase for the SSH private key at `key_path`.
#[tauri::command]
pub async fn cred_set_ssh(key_path: String, passphrase: String) -> AppResult<()> {
    crate::creds::set_ssh_passphrase(&key_path, &passphrase)
}

#[tauri::command]
pub async fn cred_clear_ssh(key_path: String) -> AppResult<()> {
    crate::creds::clear_ssh_passphrase(&key_path)
}

/// Create a pull/merge request (source → target branch); returns its web URL.
#[tauri::command]
pub async fn forge_create_pull(
    path: String,
    title: String,
    body: String,
    source: String,
    target: String,
    expected_repository: Option<forge::PullRepository>,
) -> AppResult<String> {
    let rr = forge::require_ref(&path)?;
    if let Some(expected) = expected_repository {
        expected.verify(&rr)?;
    }
    let token = forge_token(&rr).await?;
    forge::create_pull(&rr, &token, &title, &body, &source, &target).await
}

/// Open a URL in the user's default browser (used for PR/issue links).
#[tauri::command]
pub async fn open_external(url: String) -> AppResult<()> {
    // Only follow web links; never shell-execute arbitrary schemes.
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(AppError::Msg("refusing to open non-http URL".into()));
    }
    #[cfg(target_os = "macos")]
    let mut cmd = std::process::Command::new("open");
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("rundll32.exe");
        c.arg("url.dll,FileProtocolHandler");
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = std::process::Command::new("xdg-open");

    cmd.arg(&url);
    cmd.hide_console(); // no Windows console flash (no-op elsewhere)
    cmd.spawn().map_err(|e| AppError::Msg(format!("open: {e}")))?;
    Ok(())
}

/// Open a repository folder in VS Code, Zed, a terminal, or the OS file manager.
#[tauri::command]
pub async fn open_in(kind: String, path: String) -> AppResult<()> {
    tauri::async_runtime::spawn_blocking(move || open_repository_in(&kind, &path))
        .await
        .map_err(|error| AppError::Msg(format!("Could not start external tool: {error}")))?
}

fn open_repository_in(kind: &str, path: &str) -> AppResult<()> {
    #[cfg(target_os = "macos")]
    {
        let result = macos_folder_command(kind, path)?.output()?;
        if !result.status.success() {
            let details = String::from_utf8_lossy(&result.stderr);
            return Err(AppError::Msg(format!("Could not open folder: {}", details.trim())));
        }
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        // Pass the folder as an argument to the editor executable. Resolving a
        // command shim inside the repository can select a repository file.
        let mut cmd = match kind {
            "editor" => {
                let mut c = std::process::Command::new(windows_code_executable()
                    .ok_or_else(|| AppError::Msg("Visual Studio Code could not be found".into()))?);
                c.arg("--").arg(path);
                c
            }
            "terminal" => {
                use std::os::windows::process::CommandExt;
                use windows_sys::Win32::System::Threading::CREATE_NEW_CONSOLE;

                let system = std::env::var_os("SystemRoot").map(std::path::PathBuf::from)
                    .filter(|root| root.is_absolute())
                    .ok_or_else(|| AppError::Msg("Windows system directory could not be found".into()))?;
                std::process::Command::new(system.join("System32").join("cmd.exe"))
                    .arg("/D")
                    .current_dir(path)
                    .creation_flags(CREATE_NEW_CONSOLE)
                    .spawn()
                    .map_err(|error| AppError::Msg(format!("Could not open terminal: {error}")))?;
                return Ok(());
            }
            "finder" => {
                let mut c = std::process::Command::new("explorer");
                c.arg(path);
                c
            }
            _ => return Err(AppError::Msg(format!("unknown target: {kind}"))),
        };
        // Editors and the file manager do not need a console.
        cmd.hide_console();
        cmd.spawn().map_err(|e| AppError::Msg(format!("open: {e}")))?;
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut cmd = match kind {
            "editor" => {
                let mut c = std::process::Command::new("code");
                c.arg(path);
                c
            }
            "finder" => {
                let mut c = std::process::Command::new("xdg-open");
                c.arg(path);
                c
            }
            "terminal" => return open_linux_terminal(path),
            _ => return Err(AppError::Msg(format!("unknown target: {kind}"))),
        };
        cmd.spawn().map_err(|e| AppError::Msg(format!("open: {e}")))?;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn macos_folder_command(kind: &str, path: &str) -> AppResult<std::process::Command> {
    let bundle = match kind {
        "editor" => Some("com.microsoft.VSCode"),
        "zed" => Some("dev.zed.Zed"),
        "terminal" => Some("com.apple.Terminal"),
        "finder" => None,
        _ => return Err(AppError::Msg(format!("unknown target: {kind}"))),
    };
    // Launch Services sends the folder to an already-running editor as well.
    let mut command = std::process::Command::new("/usr/bin/open");
    if let Some(bundle) = bundle {
        command.args(["-b", bundle]);
    }
    command.args(["--", path]);
    Ok(command)
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn macos_open_passes_the_repository_path_as_one_argument() {
    let path = "/tmp/repo & team's notes";
    for (kind, bundle) in [
        ("editor", "com.microsoft.VSCode"),
        ("zed", "dev.zed.Zed"),
        ("terminal", "com.apple.Terminal"),
    ] {
        let command = macos_folder_command(kind, path).unwrap();
        assert_eq!(command.get_program(), "/usr/bin/open");
        assert!(command.get_args().eq(["-b", bundle, "--", path]));
    }
}

#[cfg(target_os = "windows")]
fn windows_code_executable() -> Option<std::path::PathBuf> {
    let standard = [
        ("LOCALAPPDATA", "Programs/Microsoft VS Code"),
        ("ProgramFiles", "Microsoft VS Code"),
        ("ProgramFiles(x86)", "Microsoft VS Code"),
    ].into_iter().filter_map(|(variable, directory)| {
        std::env::var_os(variable).map(|path| std::path::PathBuf::from(path).join(directory).join("Code.exe"))
    });
    let search = std::env::var_os("PATH").unwrap_or_default();
    standard.filter(|candidate| candidate.is_absolute()).find(|candidate| candidate.is_file())
        .or_else(|| windows_code_on_path(std::env::split_paths(&search)))
}

#[cfg(any(target_os = "windows", test))]
fn windows_code_on_path(directories: impl IntoIterator<Item = std::path::PathBuf>) -> Option<std::path::PathBuf> {
    directories.into_iter().filter(|directory| directory.is_absolute()).find_map(|directory| {
        let direct = directory.join("Code.exe");
        if direct.is_file() {
            return Some(direct);
        }
        if directory.file_name().is_some_and(|name| name.eq_ignore_ascii_case("bin")) {
            let installed = directory.parent()?.join("Code.exe");
            return installed.is_file().then_some(installed);
        }
        None
    })
}

#[cfg(test)]
#[test]
fn windows_code_resolution_handles_the_bin_directory_without_using_relative_path_entries() {
    let fixture = tempfile::tempdir().unwrap();
    let installed = fixture.path().join("Editor & Tools").join("Visual Studio Code");
    let bin = installed.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("code.cmd"), "").unwrap();
    let executable = installed.join("Code.exe");
    std::fs::write(&executable, "").unwrap();
    assert_eq!(windows_code_on_path([std::path::PathBuf::from("."), bin]), Some(executable));
}

#[cfg(all(unix, not(target_os = "macos")))]
fn open_linux_terminal(path: &str) -> AppResult<()> {
    use std::io::ErrorKind;
    use std::process::Command;

    let candidates: &[(&str, &[&str])] = &[
        ("gnome-terminal", &["--working-directory", path]),
        ("konsole", &["--workdir", path]),
        ("xfce4-terminal", &["--working-directory", path]),
        ("kitty", &["--directory", path]),
        ("alacritty", &["--working-directory", path]),
        ("x-terminal-emulator", &[]),
        ("xterm", &[]),
    ];
    for (program, args) in candidates {
        match Command::new(program).args(*args).current_dir(path).spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || { let _ = child.wait(); });
                return Ok(());
            }
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(AppError::Msg(format!("Could not open {program}: {error}"))),
        }
    }
    Err(AppError::Msg("No supported external terminal is installed".into()))
}

fn repo_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("repo")
        .to_string()
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CloneProvider {
    #[serde(rename = "github")]
    GitHub,
    #[serde(rename = "gitlab")]
    GitLab,
    Bitbucket,
    AzureDevOps,
}

/// Clone `url` into `dir` and register the new repository.
#[tauri::command]
pub async fn clone_repo(url: String, dir: String, provider: Option<CloneProvider>, db: State<'_, Db>) -> AppResult<RepoMeta> {
    let credential = match provider {
        Some(CloneProvider::GitHub) => {
            let name = url.strip_prefix("https://github.com/").and_then(|path| path.strip_suffix(".git"));
            if name.and_then(forge::github_clone_url).as_deref() != Some(&url) {
                return Err(AppError::Msg("The GitHub credential can only clone a GitHub.com HTTPS repository".into()));
            }
            let token = forge::github_oauth::api_token(None).await?
                .ok_or_else(|| AppError::Msg("Connect a GitHub account first".into()))?;
            Some(git::CloneCredential::GitHub(token))
        }
        Some(CloneProvider::GitLab) => {
            let name = url.strip_prefix("https://gitlab.com/").and_then(|path| path.strip_suffix(".git"));
            if name.and_then(forge::gitlab_clone_url).as_deref() != Some(&url) {
                return Err(AppError::Msg("The GitLab credential can only clone a GitLab.com HTTPS repository".into()));
            }
            let token = forge::gitlab_oauth::api_token().await?
                .ok_or_else(|| AppError::Msg("Connect a GitLab account first".into()))?;
            Some(git::CloneCredential::GitLab(token))
        }
        Some(CloneProvider::Bitbucket) => Some(git::CloneCredential::Bitbucket(forge::bitbucket::clone_token(&url)?)),
        Some(CloneProvider::AzureDevOps) => Some(git::CloneCredential::AzureDevOps(forge::azure_devops::clone_credential(&url).await?)),
        None => None,
    };
    let destination = dir.clone();
    tauri::async_runtime::spawn_blocking(move || git::clone(&url, &destination, credential.as_ref()))
        .await.map_err(|error| AppError::Msg(format!("Git clone task: {error}")))??;
    git::validate(&dir)?;
    let name = repo_name(&dir);
    db.add_or_touch(&dir, &name)
}

/// Initialize a new repository at `dir` and register it.
#[tauri::command]
pub fn init_repo(dir: String, db: State<Db>) -> AppResult<RepoMeta> {
    git::init(&dir)?;
    let name = repo_name(&dir);
    db.add_or_touch(&dir, &name)
}

// ---- identity profiles (SPEC #6) ---------------------------------------

/// Generate an SSH keypair under `~/.ssh` and return its path + public key so
/// the profile UI can wire it in. Passphrase is fed to `ssh-keygen`, not stored.
#[tauri::command]
pub async fn ssh_keygen(
    name: String,
    key_type: String,
    passphrase: String,
    comment: String,
) -> AppResult<GeneratedKey> {
    git::ssh_keygen(&name, &key_type, &passphrase, &comment)
}

/// Generate a GPG signing key and return its fingerprint (for `user.signingkey`).
/// Passphrase is fed to `gpg` over stdin, not stored.
#[tauri::command]
pub async fn gpg_keygen(
    name: String,
    email: String,
    passphrase: String,
    algo: String,
) -> AppResult<GeneratedKey> {
    git::gpg_keygen(&name, &email, &passphrase, &algo)
}

#[tauri::command]
pub fn profiles_list(db: State<Db>) -> AppResult<Vec<Profile>> {
    db.profiles()
}

#[tauri::command]
pub fn profile_save(profile: Profile, db: State<Db>) -> AppResult<Profile> {
    db.save_profile(&profile)
}

#[tauri::command]
pub fn profile_delete(id: i64, db: State<Db>) -> AppResult<()> {
    db.delete_profile(id)
}

/// Apply a profile to a repo's local git config, or the global config.
#[tauri::command]
pub fn profile_apply(path: String, profile: Profile, global: bool) -> AppResult<()> {
    git::apply_profile(&path, &profile, global)
}

/// Effective (name, email) identity for a repo.
#[tauri::command]
pub fn repo_identity(path: String) -> AppResult<(String, String)> {
    git::identity(&path)
}

/// Subject of the last HEAD reflog action, or null (for the Undo affordance).
#[tauri::command]
pub fn last_action(path: String) -> AppResult<Option<String>> {
    Ok(git::last_action(&path))
}

/// Undo the last safely-reversible action; returns a short description.
#[tauri::command]
pub async fn head_drop(
    path: String,
    action: String,
    expected: Option<String>,
    expected_ref: Option<String>,
    expected_target: Option<String>,
) -> AppResult<git::HeadDropResult> {
    git::head_drop(&path, &action, expected.as_deref(), expected_ref.as_deref(), expected_target.as_deref())
}

#[tauri::command]
pub fn undo(path: String) -> AppResult<String> {
    git::undo(&path)
}

#[tauri::command]
pub async fn redo(path: String) -> AppResult<String> {
    git::redo(&path)
}

/// All tags, newest first.
#[tauri::command]
pub fn tag_list(path: String) -> AppResult<Vec<String>> {
    git::tag_list(&path)
}

/// Delete a remote branch or only its local tracking reference.
#[tauri::command]
pub async fn branch_delete_remote(path: String, remote: String, branch: String, local_only: Option<bool>) -> AppResult<()> {
    git::branch_delete_remote(&path, &remote, &branch, local_only.unwrap_or(false))
}

/// Commits that touched `file` (newest first); `rev` scopes to a commit.
#[tauri::command]
pub async fn file_history(path: String, file: String, rev: String, limit: u32) -> AppResult<Vec<FileLog>> {
    git::file_history(&path, &file, &rev, limit)
}

/// Line-by-line blame of `file` at `rev` ("" = working tree).
#[tauri::command]
pub async fn blame(path: String, file: String, rev: String, old_path: Option<String>) -> AppResult<Vec<BlameLine>> {
    git::blame_at(&path, &file, &rev, old_path.as_deref())
}

#[tauri::command]
pub async fn worktree_list(path: String, db: State<'_, Db>) -> AppResult<Vec<Worktree>> {
    let mut worktrees = git::worktree_list(&path)?;
    let active = std::fs::canonicalize(&path).ok();
    let known = db.registered_paths()?;
    for worktree in &mut worktrees {
        let Ok(canonical) = std::fs::canonicalize(&worktree.path) else {
            continue;
        };
        if active.as_ref() == Some(&canonical) {
            worktree.path.clone_from(&path);
        } else if let Some(registered) = known.get(&canonical) {
            worktree.path.clone_from(registered);
        }
    }
    Ok(worktrees)
}

#[tauri::command]
pub async fn worktree_add(path: String, name: String, create: bool, base: Option<String>) -> AppResult<String> {
    git::worktree_add(&path, &name, create, base.as_deref())
}

#[tauri::command]
pub async fn worktree_remove(path: String, wt_path: String, force: bool) -> AppResult<()> {
    git::worktree_remove(&path, &wt_path, force)
}

#[tauri::command]
pub async fn worktree_lock(path: String, wt_path: String, lock: bool) -> AppResult<()> {
    git::worktree_lock(&path, &wt_path, lock)
}

#[tauri::command]
pub async fn worktree_prune(path: String) -> AppResult<()> {
    git::worktree_prune(&path)
}

#[tauri::command]
pub async fn stash_list(path: String) -> AppResult<Vec<StashEntry>> {
    git::stash_list(&path)
}

#[tauri::command]
pub async fn stash_save(path: String, message: Option<String>, untracked: bool) -> AppResult<()> {
    git::stash_save(&path, message.as_deref(), untracked)
}

#[tauri::command]
pub async fn stash_apply(path: String, id: String) -> AppResult<()> {
    git::stash_apply(&path, &id)
}

#[tauri::command]
pub async fn stash_pop(path: String, id: String) -> AppResult<()> {
    git::stash_pop(&path, &id)
}

#[tauri::command]
pub async fn stash_drop(path: String, id: String) -> AppResult<()> {
    git::stash_drop(&path, &id)
}

#[tauri::command]
pub async fn watch_repo(path: String, app: AppHandle, watchers: State<'_, Watchers>) -> AppResult<()> {
    watcher::watch(&app, &watchers, &path)
}

#[tauri::command]
pub fn unwatch_repo(path: String, watchers: State<Watchers>) -> AppResult<()> {
    watcher::unwatch(&watchers, &path);
    Ok(())
}
