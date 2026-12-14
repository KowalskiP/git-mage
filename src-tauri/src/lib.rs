pub mod agent_permissions;
mod ai;
mod agents;
mod creds;
mod credentials;
mod db;
mod error;
mod forge;
mod git;
mod http;
mod ipc;
mod model;
mod supervisor;
mod terminal;
mod watcher;

#[cfg(desktop)]
mod menu;

use db::Db;
use supervisor::Supervisor;
use terminal::Terminals;
use tauri::Manager;
use watcher::Watchers;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut builder = tauri::Builder::default().plugin(tauri_plugin_dialog::init());
    // Auto-update + relaunch are desktop-only (GitHub Releases endpoint).
    #[cfg(desktop)]
    {
        builder = builder
            .plugin(tauri_plugin_updater::Builder::new().build())
            .plugin(tauri_plugin_process::init())
            .menu(menu::build)
            .on_menu_event(menu::on_event);
    }
    builder
        .manage(Watchers::default())
        .manage(Supervisor::default())
        .manage(Terminals::default())
        .setup(|app| {
            if let Ok(resources) = app.path().resource_dir() {
                git::cmd::set_bundled_tools(resources.join("git-tools").join("bin"));
            }
            #[cfg(target_os = "linux")]
            if let Some(trust) = git::cmd::prepare_bundled_git_trust()? {
                app.manage(trust);
            }
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let db = Db::open(&dir.join("gitmage.sqlite"))?;
            if let Some(executable) = db.startup_setting(git::cmd::GIT_EXECUTABLE_SETTING)? {
                git::cmd::set_git_executable(&executable);
            }
            if let Some(identity) = db.startup_setting(forge::bitbucket_ssh::IDENTITY_SETTING)? {
                forge::bitbucket_ssh::set_identity(&identity);
            }
            app.manage(db);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            ipc::commands::check_for_updates,
            ipc::commands::ai_models,
            ipc::commands::ai_cloud_models,
            ipc::commands::ai_azure_resource,
            ipc::commands::ai_save_azure_resource,
            ipc::commands::ai_key_configured,
            ipc::commands::ai_key_managed,
            ipc::commands::ai_save_key,
            ipc::commands::ai_clear_key,
            ipc::commands::ai_pull_draft,
            ipc::commands::ai_commit_draft,
            ipc::commands::ai_commit_plan,
            ipc::commands::ai_history_plan,
            ipc::commands::apply_commit_plan,
            ipc::commands::ai_conflict_draft,
            ipc::commands::list_repos,
            ipc::commands::open_repo,
            ipc::commands::remove_repo,
            ipc::commands::set_favorite,
            ipc::commands::repo_status,
            ipc::commands::graph_load,
            ipc::commands::graph_default_refs,
            ipc::commands::graph_more,
            ipc::commands::graph_reachable,
            ipc::commands::commit_detail,
            ipc::commands::commit_diff,
            ipc::commands::range_patch,
            ipc::commands::gitkraken_has_credential,
            ipc::commands::gitkraken_save_credential,
            ipc::commands::gitkraken_clear_credential,
            ipc::commands::list_cloud_patches,
            ipc::commands::read_cloud_patch_draft,
            ipc::commands::read_cloud_patch_access,
            ipc::commands::change_cloud_patch_access,
            ipc::commands::download_cloud_patch,
            ipc::commands::preview_cloud_patch,
            ipc::commands::publish_cloud_patch,
            ipc::commands::apply_cloud_patch,
            ipc::commands::cloud_team_conflicts,
            ipc::commands::publish_team_activity,
            ipc::commands::sync_team_activity,
            ipc::commands::withdraw_team_activity,
            ipc::commands::invite_conflict_author,
            ipc::commands::apply_local_patch,
            ipc::commands::write_patch_file,
            ipc::commands::wip_diff,
            ipc::commands::diff_sides,
            ipc::commands::file_hunks,
            ipc::commands::apply_hunk,
            ipc::commands::discard_hunk,
            ipc::commands::discard_all,
            ipc::commands::discard_staged,
            ipc::commands::has_staged_discard,
            ipc::commands::undo_staged_discard,
            ipc::commands::stage,
            ipc::commands::unstage,
            ipc::commands::stage_all,
            ipc::commands::ignore_and_untrack,
            ipc::commands::unstage_all,
            ipc::commands::commit,
            ipc::commands::list_branches,
            ipc::commands::branch_list,
            ipc::commands::checkout,
            ipc::commands::create_branch,
            ipc::commands::fetch,
            ipc::commands::pull,
            ipc::commands::push,
            ipc::commands::merge,
            ipc::commands::remote_merge_relation,
            ipc::commands::preview_team_merge_conflicts,
            ipc::commands::gitkraken_organizations,
            ipc::commands::gitkraken_organization_members,
            ipc::commands::preview_remote_merge,
            ipc::commands::create_branch_at,
            ipc::commands::branch_delete,
            ipc::commands::branch_rename,
            ipc::commands::tag_create,
            ipc::commands::tag_delete,
            ipc::commands::resolve_conflict,
            ipc::commands::mark_conflict_resolved,
            ipc::commands::launch_difftool,
            ipc::commands::launch_mergetool,
            ipc::commands::conflict_content,
            ipc::commands::write_resolution,
            ipc::commands::merge_continue,
            ipc::commands::merge_abort,
            ipc::commands::remote_list,
            ipc::commands::remote_add,
            ipc::commands::remote_remove,
            ipc::commands::remote_rename,
            ipc::commands::remote_set_url,
            ipc::commands::cherry_pick,
            ipc::commands::revert,
            ipc::commands::reset,
            ipc::commands::sequencer_continue,
            ipc::commands::sequencer_abort,
            ipc::commands::rebase,
            ipc::commands::rebase_continue,
            ipc::commands::rebase_abort,
            ipc::commands::rebase_todo_commits,
            ipc::commands::rebase_stack,
            ipc::commands::stack_receipt,
            ipc::commands::undo_stack_rebase,
            ipc::commands::push_stack,
            ipc::commands::rebase_interactive,
            ipc::commands::get_setting,
            ipc::commands::set_setting,
            ipc::commands::detect_agents,
            ipc::commands::new_agent_session,
            ipc::commands::agent_session_in_worktree,
            ipc::commands::validate_agent_branch,
            ipc::commands::agent_write,
            ipc::commands::agent_pending_permissions,
            ipc::commands::agent_respond_permission,
            ipc::commands::agent_resize,
            ipc::commands::agent_kill,
            ipc::commands::agent_sessions,
            ipc::commands::agent_buffer,
            ipc::commands::terminal_open,
            ipc::commands::terminal_write,
            ipc::commands::terminal_resize,
            ipc::commands::terminal_kill,
            ipc::commands::terminal_list,
            ipc::commands::terminal_buffer,
            ipc::commands::submodule_list,
            ipc::commands::submodule_update,
            ipc::commands::submodule_sync,
            ipc::commands::lfs_status,
            ipc::commands::lfs_pull,
            ipc::commands::lfs_track,
            ipc::commands::lfs_lock,
            ipc::commands::lfs_unlock,
            ipc::commands::signing_config,
            ipc::commands::set_signing,
            ipc::commands::gitflow_status,
            ipc::commands::gitflow_set_update_submodules,
            ipc::commands::gitflow_init,
            ipc::commands::gitflow_start,
            ipc::commands::gitflow_finish,
            ipc::commands::bitbucket_personal_connected,
            ipc::commands::bitbucket_personal_connect,
            ipc::commands::bitbucket_personal_disconnect,
            ipc::commands::bitbucket_my_pulls,
            ipc::commands::bitbucket_clone_repositories,
            ipc::commands::forge_detect,
            ipc::commands::forge_set_token,
            ipc::commands::forge_gitlab_oauth_connect,
            ipc::commands::forge_github_device_begin,
            ipc::commands::forge_github_device_poll,
            ipc::commands::forge_github_device_cancel,
            ipc::commands::forge_clear_token,
            ipc::commands::azure_devops_connected,
            ipc::commands::azure_devops_begin,
            ipc::commands::azure_devops_poll,
            ipc::commands::azure_devops_cancel,
            ipc::commands::azure_devops_disconnect,
            ipc::commands::azure_devops_organizations,
            ipc::commands::azure_devops_repositories,
            ipc::commands::azure_devops_pull_requests,
            ipc::commands::azure_devops_pull_details,
            ipc::commands::azure_devops_file_diff,
            ipc::commands::jira_connection,
            ipc::commands::jira_connect,
            ipc::commands::jira_disconnect,
            ipc::commands::jira_projects,
            ipc::commands::jira_issues,
            ipc::commands::forge_pulls,
            ipc::commands::github_generate_ssh_key,
            ipc::commands::github_upload_ssh_key,
            ipc::commands::github_list_clone_repositories,
            ipc::commands::gitlab_list_clone_repositories,
            ipc::commands::forge_pull_diff,
            ipc::commands::github_fetch_pull_head,
            ipc::commands::github_checkout_pull_head,
            ipc::commands::forge_pull_merge_options,
            ipc::commands::forge_merge_pull,
            ipc::commands::forge_pull_fields,
            ipc::commands::forge_pull_field_options,
            ipc::commands::forge_change_pull_field,
            ipc::commands::forge_issues,
            ipc::commands::forge_create_pull,
            ipc::commands::connection_info,
            ipc::commands::cred_set_https,
            ipc::commands::cred_clear_https,
            ipc::commands::cred_set_ssh,
            ipc::commands::cred_clear_ssh,
            ipc::commands::open_external,
            ipc::commands::open_in,
            ipc::commands::clone_repo,
            ipc::commands::init_repo,
            ipc::commands::profiles_list,
            ipc::commands::profile_save,
            ipc::commands::profile_delete,
            ipc::commands::profile_apply,
            ipc::commands::ssh_keygen,
            ipc::commands::gpg_keygen,
            ipc::commands::repo_identity,
            ipc::commands::last_action,
            ipc::commands::head_drop,
            ipc::commands::undo,
            ipc::commands::redo,
            ipc::commands::file_history,
            ipc::commands::blame,
            ipc::commands::tag_list,
            ipc::commands::branch_delete_remote,
            ipc::commands::worktree_list,
            ipc::commands::worktree_add,
            ipc::commands::worktree_remove,
            ipc::commands::worktree_lock,
            ipc::commands::worktree_prune,
            ipc::commands::stash_list,
            ipc::commands::stash_save,
            ipc::commands::stash_apply,
            ipc::commands::stash_pop,
            ipc::commands::stash_drop,
            ipc::commands::watch_repo,
            ipc::commands::unwatch_repo,
        ])
        .run(tauri::generate_context!())
        .expect("error while running GitMage");
}
