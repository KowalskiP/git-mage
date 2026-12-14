//! Gitflow helper (SPEC §M5): start/finish feature, release and hotfix branches
//! by convention. Implemented natively on top of plain git (no dependency on
//! the `git-flow` extension), reading any `gitflow.*` config overrides written
//! by `git flow init` so it interoperates with repos already using gitflow.

use crate::git::cmd::repo_git_command;

use crate::error::{AppError, AppResult};
use crate::model::GitflowConfig;

const UPDATE_SUBMODULES: &str = "gitmage.gitflowUpdateSubmodules";
const PENDING_FLOW_MERGE: &str = "gitmage-feature-merge.json";

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct PendingFlowMerge {
    branch: String,
    #[serde(alias = "develop")]
    target: String,
    #[serde(alias = "feature_tip")]
    source_tip: String,
    #[serde(alias = "develop_tip")]
    target_tip: String,
    follow_up: Option<ReleaseFollowUp>,
    #[serde(default)]
    preserve_submodules: Vec<String>,
    merge_started: std::time::SystemTime,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct ReleaseFollowUp {
    name: String,
    kind: String,
    develop: String,
    develop_tip: String,
}

fn resolve_commit(path: &str, reference: &str) -> Option<String> {
    let output = repo_git_command(path).args(["rev-parse", "--verify", reference]).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn pending_flow_merge_path(path: &str) -> AppResult<std::path::PathBuf> {
    super::status::git_dir(path).map(|directory| directory.join(PENDING_FLOW_MERGE))
        .ok_or_else(|| AppError::Git("Could not locate the Git directory".into()))
}

fn record_flow_merge(path: &str, branch: &str, target: &str, source_tip: String, follow_up: Option<ReleaseFollowUp>, preserve: &[String]) -> AppResult<()> {
    let file = pending_flow_merge_path(path)?;
    let directory = file.parent().expect("The receipt is inside the Git directory");
    let merge_head = directory.join("MERGE_HEAD");
    if std::fs::read_to_string(&merge_head).ok().is_none_or(|value| value.trim() != source_tip) {
        return Ok(());
    }
    let Some(target_tip) = resolve_commit(path, "HEAD") else { return Ok(()) };
    let state = PendingFlowMerge {
        branch: branch.into(), target: target.into(), source_tip, target_tip, follow_up,
        preserve_submodules: preserve.to_vec(),
        merge_started: std::fs::metadata(merge_head)?.modified()?,
    };
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(temporary.as_file_mut(), &state)
        .map_err(|error| AppError::Git(format!("Could not record the paused GitFlow merge: {error}")))?;
    temporary.persist(file).map_err(|error| error.error)?;
    Ok(())
}

pub(super) fn pending_flow_merge(path: &str) -> AppResult<Option<PendingFlowMerge>> {
    let file = pending_flow_merge_path(path)?;
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let Ok(state) = serde_json::from_slice::<PendingFlowMerge>(&bytes) else { return Ok(None) };
    let merge_head = file.with_file_name("MERGE_HEAD");
    let same_merge = std::fs::metadata(&merge_head).and_then(|meta| meta.modified()).ok() == Some(state.merge_started)
        && std::fs::read_to_string(merge_head).is_ok_and(|value| value.trim() == state.source_tip)
        && current_branch(path) == state.target
        && resolve_commit(path, "HEAD").as_deref() == Some(state.target_tip.as_str());
    Ok(same_merge.then_some(state))
}

pub(super) fn clear_flow_merge(path: &str) -> AppResult<()> {
    match std::fs::remove_file(pending_flow_merge_path(path)?) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result.map_err(Into::into),
    }
}

pub(super) fn complete_flow_merge(path: &str, state: PendingFlowMerge) -> AppResult<()> {
    let reference = format!("refs/heads/{}", state.branch);
    if current_branch(path) != state.target
        || resolve_commit(path, "HEAD^1").as_deref() != Some(state.target_tip.as_str())
        || resolve_commit(path, "HEAD^2").as_deref() != Some(state.source_tip.as_str())
        || resolve_commit(path, &reference).as_deref() != Some(state.source_tip.as_str())
    {
        return Err(AppError::Git("The merge completed, but the source branch was retained because the refs changed".into()));
    }
    if let Some(follow_up) = state.follow_up {
        finish_release_into_develop(path, &state.branch, &state.source_tip, follow_up, &state.preserve_submodules)?;
    }
    run(path, &["branch", "-d", "--", &state.branch])?;
    refresh_flow_submodules_except(path, &state.preserve_submodules)
}

fn run(path: &str, args: &[&str]) -> AppResult<()> {
    let out = repo_git_command(path)
        .args(args)
        .output()
        .map_err(|e| AppError::Git(format!("git: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let outp = String::from_utf8_lossy(&out.stdout);
        return Err(AppError::Git(
            format!("{}\n{}", err.trim(), outp.trim()).trim().to_string(),
        ));
    }
    Ok(())
}

fn config_get(path: &str, key: &str) -> Option<String> {
    let out = repo_git_command(path)
        .args(["config", "--get", key])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!v.is_empty()).then_some(v)
}

fn branch_exists(path: &str, name: &str) -> bool {
    repo_git_command(path)
        .args(["rev-parse", "--verify", "--quiet", &format!("refs/heads/{name}")])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn current_branch(path: &str) -> String {
    repo_git_command(path)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

/// Resolve the production branch: gitflow config, else `main`, else `master`.
fn main_branch(path: &str) -> String {
    if let Some(m) = config_get(path, "gitflow.branch.master") {
        return m;
    }
    if branch_exists(path, "main") {
        return "main".into();
    }
    if branch_exists(path, "master") {
        return "master".into();
    }
    "main".into()
}

fn prefixes(path: &str) -> (String, String, String) {
    (
        config_get(path, "gitflow.prefix.feature").unwrap_or_else(|| "feature/".into()),
        config_get(path, "gitflow.prefix.release").unwrap_or_else(|| "release/".into()),
        config_get(path, "gitflow.prefix.hotfix").unwrap_or_else(|| "hotfix/".into()),
    )
}

/// Current gitflow configuration and the active flow branch (if any).
pub fn gitflow_status(path: &str) -> AppResult<GitflowConfig> {
    let main = main_branch(path);
    let develop = config_get(path, "gitflow.branch.develop").unwrap_or_else(|| "develop".into());
    let (feature_prefix, release_prefix, hotfix_prefix) = prefixes(path);
    let current = current_branch(path);

    let (current_kind, current_name) = if let Some(n) = current.strip_prefix(&feature_prefix) {
        ("feature".to_string(), n.to_string())
    } else if let Some(n) = current.strip_prefix(&release_prefix) {
        ("release".to_string(), n.to_string())
    } else if let Some(n) = current.strip_prefix(&hotfix_prefix) {
        ("hotfix".to_string(), n.to_string())
    } else {
        (String::new(), String::new())
    };

    Ok(GitflowConfig {
        initialized: branch_exists(path, &develop),
        update_submodules: update_submodules_enabled(path),
        main,
        develop,
        feature_prefix,
        release_prefix,
        hotfix_prefix,
        current,
        current_kind,
        current_name,
    })
}

fn update_submodules_enabled(path: &str) -> bool {
    repo_git_command(path).args(["config", "--type=bool", "--get", UPDATE_SUBMODULES])
        .output().ok().is_some_and(|output| {
            output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "true"
        })
}

pub fn gitflow_set_update_submodules(path: &str, enabled: bool) -> AppResult<()> {
    run(path, &["config", "--local", UPDATE_SUBMODULES, if enabled { "true" } else { "false" }])
}

fn protect_submodule_heads(path: &str) -> AppResult<()> {
    let output = repo_git_command(path)
        .args(["status", "--porcelain=v2", "-z", "--ignore-submodules=none", "--untracked-files=no"])
        .output()?;
    if !output.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&output.stderr).trim().into()));
    }
    if output.stdout.split(|byte| *byte == 0).any(|line| {
        matches!(line.first(), Some(b'1' | b'2' | b'u'))
            && line.splitn(4, |byte| *byte == b' ').nth(2).is_some_and(|bits| bits.starts_with(b"SC"))
    }) {
        return Err(AppError::Git(
            "Stage or preserve the checked-out submodule commits before running GitFlow with submodule updates enabled".into()
        ));
    }
    Ok(())
}

pub(super) fn refresh_flow_submodules(path: &str) -> AppResult<()> {
    refresh_flow_submodules_except(path, &[])
}

pub(super) fn changed_submodule_heads(path: &str) -> AppResult<Vec<String>> {
    let output = repo_git_command(path).args([
        "diff", "--raw", "--ignore-submodules=dirty", "--no-renames", "-z", "--",
    ]).output()?;
    if !output.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&output.stderr).trim().into()));
    }
    let mut fields = output.stdout.split(|byte| *byte == 0);
    let mut submodules = Vec::new();
    while let (Some(metadata), Some(file)) = (fields.next(), fields.next()) {
        if metadata.starts_with(b":160000 160000 ") {
            submodules.push(std::str::from_utf8(file)
                .map_err(|error| AppError::Git(format!("Could not read submodule path: {error}")))?
                .to_owned());
        }
    }
    Ok(submodules)
}

pub(super) fn refresh_flow_submodules_except(path: &str, preserve: &[String]) -> AppResult<()> {
    if !update_submodules_enabled(path) {
        return Ok(());
    }
    let output = repo_git_command(path).args(["ls-files", "--stage", "-z"]).output()?;
    if !output.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&output.stderr).trim().into()));
    }
    let entries = std::str::from_utf8(&output.stdout)
        .map_err(|error| AppError::Git(format!("Could not read submodule paths: {error}")))?;
    let mut args = vec!["submodule", "update", "--checkout", "--recursive", "--"];
    for (stage, file) in entries.split_terminator('\0').filter_map(|entry| entry.split_once('\t')) {
        if !stage.starts_with("160000 ") || !stage.ends_with(" 0") || preserve.iter().any(|entry| entry == file) {
            continue;
        }
        let directory = std::path::Path::new(path).join(file);
        if directory.join(".git").exists() {
            let status = repo_git_command(&directory).args([
                "status", "--porcelain", "-z", "--ignore-submodules=none", "--untracked-files=normal",
            ]).output()?;
            if !status.status.success() {
                return Err(AppError::Git(String::from_utf8_lossy(&status.stderr).trim().into()));
            }
            if !status.stdout.is_empty() {
                continue;
            }
        } else if directory.exists() && (directory.is_file() || std::fs::read_dir(&directory)?.next().is_some()) {
            // Git refuses to clone over a populated path.
            continue;
        }
        args.push(file);
    }
    if args.len() == 5 {
        return Ok(());
    }
    super::ops::run(path, &args, true)
        .map_err(|error| AppError::Git(format!(
            "GitFlow updated the branches, but submodule update failed: {error}"
        )))
}

/// Initialise gitflow: create the develop branch off main if missing and record
/// the standard branch/prefix config.
pub fn gitflow_init(path: &str) -> AppResult<()> {
    let main = main_branch(path);
    let develop = config_get(path, "gitflow.branch.develop").unwrap_or_else(|| "develop".into());

    if !branch_exists(path, &develop) {
        if branch_exists(path, &main) {
            run(path, &["branch", &develop, &main])?;
        } else {
            // Unborn/empty repo: just create the branch at HEAD.
            run(path, &["branch", &develop])?;
        }
    }
    let set = |k: &str, v: &str| run(path, &["config", k, v]);
    set("gitflow.branch.master", &main)?;
    set("gitflow.branch.develop", &develop)?;
    set("gitflow.prefix.feature", "feature/")?;
    set("gitflow.prefix.release", "release/")?;
    set("gitflow.prefix.hotfix", "hotfix/")?;
    Ok(())
}

fn prefix_for(cfg: &GitflowConfig, kind: &str) -> AppResult<String> {
    match kind {
        "feature" => Ok(cfg.feature_prefix.clone()),
        "release" => Ok(cfg.release_prefix.clone()),
        "hotfix" => Ok(cfg.hotfix_prefix.clone()),
        _ => Err(AppError::Msg(format!("unknown gitflow kind: {kind}"))),
    }
}

/// Start a flow branch: feature/release branch off develop, hotfix off main.
pub fn gitflow_start(path: &str, kind: &str, name: &str) -> AppResult<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::Msg("Branch name is empty".into()));
    }
    let cfg = gitflow_status(path)?;
    let branch = format!("{}{}", prefix_for(&cfg, kind)?, name);
    let base = if kind == "hotfix" { &cfg.main } else { &cfg.develop };
    if cfg.update_submodules {
        protect_submodule_heads(path)?;
    }
    run(path, &["checkout", "--no-recurse-submodules", "-b", &branch, base])?;
    refresh_flow_submodules(path)
}

pub fn gitflow_finish_rebased_feature(path: &str, name: &str) -> AppResult<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::Msg("Branch name is empty".into()));
    }
    let cfg = gitflow_status(path)?;
    let branch = format!("{}{name}", cfg.feature_prefix);
    ensure_targets_available(path, &[&cfg.develop])?;
    super::rebase_stack::rebase_feature_for_gitflow(path, &cfg.develop, &branch)
}

pub(super) fn merge_finished_feature(path: &str, branch: &str, develop: &str) -> AppResult<()> {
    ensure_targets_available(path, &[develop])?;
    run(path, &["checkout", "--no-recurse-submodules", develop])?;
    let message = format!("Merge {branch} into {develop}");
    let mut args = vec!["-c", "submodule.recurse=false", "merge", "--no-ff"];
    if super::signing_config(path)?.sign {
        args.push("--gpg-sign");
    }
    args.extend(["-m", &message, branch]);
    run(path, &args)?;
    run(path, &["branch", "-d", "--", branch])
}

fn merge_release_branch(path: &str, branch: &str, target: &str, source_tip: &str, follow_up: Option<ReleaseFollowUp>, preserve: &[String]) -> AppResult<()> {
    run(path, &["checkout", "--no-recurse-submodules", target])?;
    let message = format!("Merge {branch} into {target}");
    if let Err(error) = run(path, &["-c", "submodule.recurse=false", "merge", "--no-ff", "-m", &message, source_tip]) {
        record_flow_merge(path, branch, target, source_tip.into(), follow_up, preserve)?;
        return Err(error);
    }
    Ok(())
}

fn finish_release_into_develop(path: &str, branch: &str, source_tip: &str, follow_up: ReleaseFollowUp, preserve: &[String]) -> AppResult<()> {
    ensure_targets_available(path, &[&follow_up.develop])?;
    if resolve_commit(path, &format!("refs/heads/{}", follow_up.develop)).as_deref() != Some(&follow_up.develop_tip) {
        return Err(AppError::Git("The production merge completed, but the development branch moved before the second merge".into()));
    }
    run(path, &["tag", "-a", "-m", &format!("{} {}", follow_up.kind, follow_up.name), "--", &follow_up.name])?;
    merge_release_branch(path, branch, &follow_up.develop, source_tip, None, preserve)
}

/// Finish a flow branch: merge into the target branch(es), tag release/hotfix,
/// and delete the branch. Merge conflicts surface as an error and leave the
/// repo mid-merge for resolution via the normal conflict flow.
pub fn gitflow_finish(path: &str, kind: &str, name: &str) -> AppResult<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::Msg("Branch name is empty".into()));
    }
    let cfg = gitflow_status(path)?;
    let branch = format!("{}{}", prefix_for(&cfg, kind)?, name);
    if !branch_exists(path, &branch) {
        return Err(AppError::Git(format!("no such branch: {branch}")));
    }

    let targets: &[&str] = match kind {
        "feature" => &[&cfg.develop],
        "release" | "hotfix" => &[&cfg.main, &cfg.develop],
        _ => return Err(AppError::Msg(format!("unknown gitflow kind: {kind}"))),
    };
    ensure_targets_available(path, targets)?;
    super::ops::require_idle_worktree(path)?;
    let preserve = if cfg.update_submodules { changed_submodule_heads(path)? } else { Vec::new() };
    let source_tip = resolve_commit(path, &format!("refs/heads/{branch}"))
        .ok_or_else(|| AppError::Git(format!("Could not resolve {branch}")))?;

    match kind {
        "feature" => {
            if let Err(error) = merge_finished_feature(path, &branch, &cfg.develop) {
                record_flow_merge(path, &branch, &cfg.develop, source_tip, None, &preserve)?;
                return Err(error);
            }
            return refresh_flow_submodules_except(path, &preserve);
        }
        "release" | "hotfix" => {
            let tag_ref = format!("refs/tags/{name}");
            run(path, &["check-ref-format", &tag_ref])?;
            if resolve_commit(path, &tag_ref).is_some() {
                return Err(AppError::Git(format!("Tag '{name}' already exists")));
            }
            let follow_up = ReleaseFollowUp {
                name: name.into(),
                kind: kind.into(),
                develop_tip: resolve_commit(path, &format!("refs/heads/{}", cfg.develop))
                    .ok_or_else(|| AppError::Git(format!("Could not resolve {}", cfg.develop)))?,
                develop: cfg.develop.clone(),
            };
            // A paused production merge owns the follow-up until it is resolved.
            merge_release_branch(path, &branch, &cfg.main, &source_tip, Some(follow_up.clone()), &preserve)?;
            finish_release_into_develop(path, &branch, &source_tip, follow_up, &preserve)?;
        }
        _ => return Err(AppError::Msg(format!("unknown gitflow kind: {kind}"))),
    }
    run(path, &["branch", "-d", &branch])?;
    refresh_flow_submodules_except(path, &preserve)
}

fn ensure_targets_available(path: &str, targets: &[&str]) -> AppResult<()> {
    let current_path = std::fs::canonicalize(path)?;
    for worktree in super::worktree::worktree_entries(path)? {
        if std::fs::canonicalize(&worktree.path).ok().as_ref() == Some(&current_path) {
            continue;
        }
        let branch = worktree.branch.or_else(|| super::worktree::reserved_branch(&worktree.path));
        if let Some(checked_out) = branch.filter(|branch| targets.contains(&branch.as_str())) {
            return Err(AppError::Git(format!(
                "Branch '{checked_out}' is already checked out or in use at '{}'",
                worktree.path
            )));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn g(dir: &Path, args: &[&str]) {
        assert!(
            repo_git_command(dir).args(args).output().unwrap().status.success(),
            "git {args:?}"
        );
    }

    fn init_repo(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        g(dir, &["init", "-q", "-b", "main"]);
        g(dir, &["config", "user.email", "t@t"]);
        g(dir, &["config", "user.name", "t"]);
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        g(dir, &["add", "."]);
        g(dir, &["commit", "-q", "-m", "base"]);
    }

    #[test]
    fn init_start_finish_feature() {
        let dir = std::env::temp_dir().join(format!("gitmage-flow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        init_repo(&dir);
        let p = dir.to_str().unwrap();

        let cfg = gitflow_status(p).unwrap();
        assert!(!cfg.initialized, "no develop yet");
        assert_eq!(cfg.main, "main");

        gitflow_init(p).unwrap();
        let cfg = gitflow_status(p).unwrap();
        assert!(cfg.initialized, "develop created");

        gitflow_start(p, "feature", "login").unwrap();
        let cfg = gitflow_status(p).unwrap();
        assert_eq!(cfg.current, "feature/login");
        assert_eq!(cfg.current_kind, "feature");
        assert_eq!(cfg.current_name, "login");

        // Make a commit on the feature branch, then finish it into develop.
        std::fs::write(dir.join("f.txt"), "feature\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "feature work"]);

        gitflow_finish(p, "feature", "login").unwrap();
        let cfg = gitflow_status(p).unwrap();
        assert_eq!(cfg.current, "develop", "back on develop");
        assert!(!branch_exists(p, "feature/login"), "feature branch deleted");
        assert!(dir.join("f.txt").exists(), "feature work merged");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn feature_merge_keeps_rename_conflicts_together_and_runs_merge_drivers() {
        let fixture = tempfile::tempdir().unwrap();
        let dir = fixture.path();
        let path = dir.to_str().unwrap();
        init_repo(dir);
        let write = |file, content| std::fs::write(dir.join(file), content).unwrap();
        let document = |first: &str| format!("{first}\n{}", "unchanged context for rename detection\n".repeat(12));
        write("old.txt", document("base"));
        write("driver.txt", "common base\n".into());
        write(".gitattributes", "driver.txt merge=keep-develop\n".into());
        g(dir, &["add", "--", "old.txt", "driver.txt", ".gitattributes"]);
        g(dir, &["commit", "-m", "Set up merge fixtures"]);
        g(dir, &["config", "merge.keep-develop.driver", "true"]);
        gitflow_init(path).unwrap();

        gitflow_start(path, "feature", "rename-conflict").unwrap();
        g(dir, &["mv", "old.txt", "new.txt"]);
        write("new.txt", document("feature"));
        write("driver.txt", "feature driver edit\n".into());
        g(dir, &["commit", "-am", "Rename and edit on feature"]);
        g(dir, &["switch", "develop"]);
        write("old.txt", document("develop"));
        write("driver.txt", "develop driver edit\n".into());
        g(dir, &["commit", "-am", "Edit on develop"]);
        g(dir, &["switch", "feature/rename-conflict"]);

        assert!(gitflow_finish(path, "feature", "rename-conflict").is_err());
        assert!(pending_flow_merge(path).unwrap().is_some());
        super::super::merge_abort(path).unwrap();
        assert!(pending_flow_merge(path).unwrap().is_none());
        assert!(branch_exists(path, "feature/rename-conflict"));

        assert!(gitflow_finish(path, "feature", "rename-conflict").is_err());
        let status = super::super::status(path).unwrap();
        assert!(status.merge_in_progress);
        assert_eq!(status.conflicted.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(), ["new.txt"]);
        let conflict = super::super::conflict_content(path, "new.txt").unwrap();
        assert!(conflict.contains("<<<<<<<"));
        assert!(conflict.contains("feature") && conflict.contains("develop"));
        assert_eq!(crate::git::read_test_text(dir.join("driver.txt")), "develop driver edit\n");

        super::super::write_resolution(path, "new.txt", &document("resolved")).unwrap();
        super::super::merge_continue(path).unwrap();
        assert!(!branch_exists(path, "feature/rename-conflict"));
        assert_eq!(current_branch(path), "develop");
        assert!(!dir.join("old.txt").exists());
        assert_eq!(crate::git::read_test_text(dir.join("new.txt")), document("resolved"));
    }

    #[test]
    fn release_with_develop_checked_out_stops_before_merging_main() {
        let fixture = std::env::temp_dir().join(format!(
            "gitmage-flow-linked-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo = fixture.join("repo");
        let linked = fixture.join("linked");
        init_repo(&repo);
        let path = repo.to_str().unwrap();
        gitflow_init(path).unwrap();
        g(&repo, &["worktree", "add", linked.to_str().unwrap(), "develop"]);
        gitflow_start(path, "release", "1.0").unwrap();
        g(&repo, &["commit", "--allow-empty", "-m", "release prep"]);

        let result = gitflow_finish(path, "release", "1.0").unwrap_err();
        assert!(result.to_string().contains("Branch 'develop' is already checked out"));
        assert_eq!(current_branch(path), "release/1.0");
        let refs = repo_git_command(&repo)
            .args(["show-ref"])
            .output()
            .unwrap();
        assert!(refs.status.success());
        let refs = String::from_utf8_lossy(&refs.stdout);
        assert!(!refs.contains("refs/tags/1.0"));
        let main = refs.lines().find(|line| line.ends_with("refs/heads/main")).unwrap();
        let develop = refs.lines().find(|line| line.ends_with("refs/heads/develop")).unwrap();
        assert_eq!(main.split_once(' ').unwrap().0, develop.split_once(' ').unwrap().0);
    }

    #[test]
    fn release_stops_before_merging_when_develop_is_reserved_by_another_worktrees_rebase() {
        let fixture = tempfile::tempdir().unwrap();
        let repo = fixture.path().join("repo");
        let linked = fixture.path().join("linked worktree");
        init_repo(&repo);
        let path = repo.to_str().unwrap();
        gitflow_init(path).unwrap();
        g(&repo, &["worktree", "add", linked.to_str().unwrap(), "develop"]);
        std::fs::write(linked.join("a.txt"), "develop edit\n").unwrap();
        g(&linked, &["commit", "-am", "Develop edit"]);
        std::fs::write(repo.join("a.txt"), "main edit\n").unwrap();
        g(&repo, &["commit", "-am", "Main edit"]);
        gitflow_start(path, "release", "2.0").unwrap();
        std::fs::write(repo.join("release.txt"), "release work\n").unwrap();
        g(&repo, &["add", "--", "release.txt"]);
        g(&repo, &["commit", "-m", "Release work"]);

        let rebase = repo_git_command(&linked).args(["rebase", "main"]).output().unwrap();
        assert!(!rebase.status.success());
        assert_eq!(current_branch(linked.to_str().unwrap()), "HEAD");

        let snapshot = || repo_git_command(&repo).args(["show-ref"]).output().unwrap().stdout;
        let before = snapshot();
        let result = gitflow_finish(path, "release", "2.0").unwrap_err();
        assert!(result.to_string().contains("Branch 'develop' is already checked out or in use"));
        assert_eq!(snapshot(), before);
        assert_eq!(current_branch(path), "release/2.0");
        assert_eq!(std::fs::read_to_string(repo.join("release.txt")).unwrap(), "release work\n");
    }

    #[test]
    fn finishing_a_rebased_feature_resumes_after_conflicts() {
        let fixture = tempfile::tempdir().unwrap();
        let dir = fixture.path();
        init_repo(dir);
        let path = dir.to_str().unwrap();
        gitflow_init(path).unwrap();
        gitflow_start(path, "feature", "conflict").unwrap();
        g(dir, &["commit", "--allow-empty", "-m", "empty feature commit"]);
        std::fs::write(dir.join("a.txt"), "feature\n").unwrap();
        g(dir, &["commit", "-am", "change on feature"]);
        g(dir, &["checkout", "develop"]);
        std::fs::write(dir.join("a.txt"), "develop\n").unwrap();
        g(dir, &["commit", "-am", "change on develop"]);
        g(dir, &["checkout", "feature/conflict"]);
        let revision = |name| {
            let output = repo_git_command(path).args(["rev-parse", name]).output().unwrap();
            assert!(output.status.success());
            output.stdout
        };
        let original_feature = revision("feature/conflict");
        let original_develop = revision("develop");
        gitflow_finish_rebased_feature(path, "conflict").unwrap();
        assert!(super::super::stack_rebase_pending(path).unwrap());
        assert!(branch_exists(path, "feature/conflict"));
        std::fs::write(dir.join("a.txt"), "resolved\n").unwrap();
        g(dir, &["add", "a.txt"]);
        super::super::continue_stack_rebase(path).unwrap().unwrap();

        assert_eq!(current_branch(path), "develop");
        assert!(!branch_exists(path, "feature/conflict"));
        assert_eq!(crate::git::read_test_text(dir.join("a.txt")), "resolved\n");
        g(dir, &["merge-base", "--is-ancestor", "HEAD^1", "HEAD^2"]);

        let finished = revision("develop");
        std::fs::write(dir.join("a.txt"), "later edits\n").unwrap();
        assert!(super::super::undo(path).is_err());
        assert_eq!(revision("develop"), finished);
        assert_eq!(crate::git::read_test_text(dir.join("a.txt")), "later edits\n");
        g(dir, &["restore", "a.txt"]);
        g(dir, &["branch", "feature/conflict"]);
        assert!(super::super::undo(path).is_err());
        assert_eq!(revision("feature/conflict"), finished);
        g(dir, &["branch", "-d", "feature/conflict"]);

        assert_eq!(super::super::undo(path).unwrap(), "Restored feature/conflict and develop");
        assert_eq!(revision("feature/conflict"), original_feature);
        assert_eq!(revision("develop"), original_develop);
        assert_eq!(current_branch(path), "feature/conflict");
        assert_eq!(crate::git::read_test_text(dir.join("a.txt")), "feature\n");
    }

    #[test]
    #[cfg(unix)]
    fn rebased_feature_and_merge_honor_ssh_signing() {
        let fixture = tempfile::tempdir().unwrap();
        let dir = fixture.path();
        let key = dir.join(".git").join("fixture-signing-key");
        init_repo(dir);
        let path = dir.to_str().unwrap();
        gitflow_init(path).unwrap();
        gitflow_start(path, "feature", "signed").unwrap();
        std::fs::write(dir.join("feature.txt"), "feature\n").unwrap();
        g(dir, &["add", "feature.txt"]);
        g(dir, &["commit", "-m", "unsigned feature"]);
        g(dir, &["checkout", "develop"]);
        g(dir, &["commit", "--allow-empty", "-m", "develop moves"]);
        g(dir, &["checkout", "feature/signed"]);

        let keygen = std::process::Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f", key.to_str().unwrap()])
            .output();
        let keygen = match keygen {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            result => result.unwrap(),
        };
        assert!(keygen.status.success());
        g(dir, &["config", "gpg.format", "ssh"]);
        g(dir, &["config", "gpg.ssh.program", "ssh-keygen"]);
        g(dir, &["config", "user.signingKey", key.to_str().unwrap()]);
        g(dir, &["config", "commit.gpgSign", "true"]);
        let allowed_signers = dir.join(".git").join("fixture-allowed-signers");
        let public_key = std::fs::read_to_string(key.with_extension("pub")).unwrap();
        std::fs::write(&allowed_signers, format!("t@t {public_key}")).unwrap();
        g(dir, &["config", "gpg.ssh.allowedSignersFile", allowed_signers.to_str().unwrap()]);
        gitflow_finish_rebased_feature(path, "signed").unwrap();
        g(dir, &["verify-commit", "HEAD", "HEAD^2"]);

        gitflow_start(path, "feature", "signed-conflict").unwrap();
        std::fs::write(dir.join("a.txt"), "feature edit\n").unwrap();
        g(dir, &["commit", "-am", "Signed feature edit"]);
        g(dir, &["switch", "develop"]);
        std::fs::write(dir.join("a.txt"), "develop edit\n").unwrap();
        g(dir, &["commit", "-am", "Signed develop edit"]);
        g(dir, &["switch", "feature/signed-conflict"]);
        gitflow_finish_rebased_feature(path, "signed-conflict").unwrap();
        assert!(super::super::stack_rebase_pending(path).unwrap());
        std::fs::write(dir.join("a.txt"), "resolved\n").unwrap();
        g(dir, &["add", "--", "a.txt"]);
        super::super::continue_stack_rebase(path).unwrap().unwrap();

        assert_eq!(current_branch(path), "develop");
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "resolved\n");
        g(dir, &["verify-commit", "HEAD", "HEAD^2"]);
    }

    #[test]
    fn release_and_hotfix_resume_both_conflicted_merges_and_tag_production() {
        for kind in ["release", "hotfix"] {
            let fixture = tempfile::tempdir().unwrap();
            let dir = fixture.path();
            let path = dir.to_str().unwrap();
            init_repo(dir);
            gitflow_init(path).unwrap();
            gitflow_start(path, kind, "1.0").unwrap();
            let source = format!("{kind}/1.0");
            let edit = |content: &str| {
                std::fs::write(dir.join("a.txt"), format!("{content}\n")).unwrap();
                g(dir, &["commit", "-am", content]);
            };
            edit("release change");
            g(dir, &["switch", "main"]);
            edit("production change");
            g(dir, &["switch", "develop"]);
            edit("development change");
            g(dir, &["switch", &source]);

            assert!(gitflow_finish(path, kind, "1.0").is_err());
            assert_eq!(current_branch(path), "main");
            assert!(resolve_commit(path, "refs/tags/1.0").is_none());
            assert!(pending_flow_merge(path).unwrap().is_some());

            super::super::write_resolution(path, "a.txt", "production resolved\n").unwrap();
            assert!(super::super::merge_continue(path).is_err());
            assert_eq!(current_branch(path), "develop");
            assert_eq!(resolve_commit(path, "refs/tags/1.0^{commit}"), resolve_commit(path, "refs/heads/main"));
            assert!(branch_exists(path, &source));
            assert!(pending_flow_merge(path).unwrap().is_some());

            super::super::write_resolution(path, "a.txt", "development resolved\n").unwrap();
            super::super::merge_continue(path).unwrap();
            assert!(!branch_exists(path, &source));
            assert_eq!(current_branch(path), "develop");
            assert!(pending_flow_merge(path).unwrap().is_none());
            assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "development resolved\n");
        }
    }

    #[test]
    fn release_merges_to_main_and_tags() {
        let dir = std::env::temp_dir().join(format!("gitmage-flow-rel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        init_repo(&dir);
        let p = dir.to_str().unwrap();
        gitflow_init(p).unwrap();

        gitflow_start(p, "release", "1.0").unwrap();
        std::fs::write(dir.join("r.txt"), "rel\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "release prep"]);

        gitflow_finish(p, "release", "1.0").unwrap();

        // Tag exists and main contains the release work.
        let tags = repo_git_command(&dir).args(["tag"]).output().unwrap();
        assert!(String::from_utf8_lossy(&tags.stdout).contains("1.0"), "tag created");
        assert!(!branch_exists(p, "release/1.0"), "release branch deleted");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
