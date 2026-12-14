//! Submodule operations (SPEC §6.8): list with status, init/update, sync.

use crate::git::cmd::repo_git_command;

use crate::error::{AppError, AppResult};
use crate::model::Submodule;

/// Submodules with their working state (`git submodule status`).
pub fn submodule_list(path: &str) -> AppResult<Vec<Submodule>> {
    let out = repo_git_command(path)
        .args(["-c", "core.quotePath=false", "submodule", "status"])
        .output()
        .map_err(|e| AppError::Git(format!("git: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        if err.trim().is_empty() {
            return Ok(vec![]);
        }
        return Err(AppError::Git(err.trim().to_string()));
    }

    let text = String::from_utf8_lossy(&out.stdout);
    let mut subs = Vec::new();
    for line in text.lines() {
        if line.is_empty() {
            continue;
        }
        let marker = line.as_bytes()[0] as char;
        let Some((sha, path_and_description)) = line[1..].split_once(' ') else {
            continue;
        };
        // Initialized submodules append a ref description. Ref names cannot
        // contain spaces, so this delimiter cannot occur inside the description.
        let (p, describe) = if matches!(marker, ' ' | '+') {
            path_and_description.rsplit_once(" (")
                .and_then(|(path, description)| Some((path, description.strip_suffix(')')?)))
                .unwrap_or((path_and_description, ""))
        } else {
            (path_and_description, "")
        };
        let status = match marker {
            '+' => "modified",
            '-' => "uninitialized",
            'U' => "conflict",
            _ => "ok",
        }
        .to_string();
        subs.push(Submodule { path: p.to_owned(), sha: sha.to_owned(), status, describe: describe.to_owned() });
    }
    Ok(subs)
}

/// Bind a checkout confirmation to the gitlink and the actual submodule HEAD.
#[derive(Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckoutSubmoduleChange {
    pub path: String,
    pub current: String,
    pub indexed: String,
    pub target: Option<String>,
    pub preserve_name: Option<String>,
}

fn read_git(path: &std::path::Path, args: &[&str]) -> AppResult<std::process::Output> {
    Ok(repo_git_command(path).args(args).output()?)
}

#[derive(Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct AutostashSubmodule {
    path: String,
    current: String,
    indexed: String,
}

fn read_config(root: &std::path::Path, value_type: &str, key: &str) -> AppResult<Option<String>> {
    let output = read_git(root, &["config", value_type, "--get", key])?;
    if output.status.code() == Some(1) {
        return Ok(None);
    }
    if !output.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&output.stderr).trim().into()));
    }
    Ok(Some(String::from_utf8_lossy(&output.stdout).trim().into()))
}

fn pull_autostash(root: &std::path::Path) -> AppResult<bool> {
    if let Some(setting) = read_config(root, "--type=bool", "pull.autostash")? {
        return Ok(setting == "true");
    }
    let head = read_git(root, &["symbolic-ref", "--short", "--quiet", "HEAD"])?;
    let branch_setting = if head.status.success() {
        let branch = String::from_utf8_lossy(&head.stdout);
        read_config(root, "--type=bool-or-str", &format!("branch.{}.rebase", branch.trim()))?
    } else {
        None
    };
    let rebase = match branch_setting {
        Some(setting) => setting != "false",
        None => read_config(root, "--type=bool-or-str", "pull.rebase")?.is_some_and(|setting| setting != "false"),
    };
    let key = if rebase { "rebase.autostash" } else { "merge.autostash" };
    Ok(read_config(root, "--type=bool", key)?.as_deref() == Some("true"))
}

pub fn autostash_submodules(path: &str, config_key: &str) -> AppResult<Vec<AutostashSubmodule>> {
    let root = std::path::Path::new(path);
    let enabled = if config_key == "pull.autostash" {
        pull_autostash(root)?
    } else {
        read_config(root, "--type=bool", config_key)?.as_deref() == Some("true")
    };
    if !enabled {
        return Ok(Vec::new());
    }
    let mut changes = Vec::new();
    for submodule in submodule_list(path)?.into_iter().filter(|item| item.status == "modified") {
        let directory = root.join(&submodule.path);
        let attached = read_git(&directory, &["symbolic-ref", "--quiet", "HEAD"])?;
        if attached.status.code() != Some(1) {
            continue;
        }
        let revision = format!(":{}", submodule.path);
        let index = read_git(root, &["rev-parse", "--verify", &revision])?;
        if !index.status.success() {
            return Err(AppError::Git(format!("Could not read the index entry for submodule '{}'", submodule.path)));
        }
        changes.push(AutostashSubmodule {
            path: submodule.path,
            current: submodule.sha,
            indexed: String::from_utf8_lossy(&index.stdout).trim().into(),
        });
    }
    Ok(changes)
}

fn submodule_names(root: &std::path::Path, revision: &str) -> AppResult<std::collections::HashMap<String, String>> {
    let output = read_git(root, &["config", "--blob", &format!("{revision}:.gitmodules"), "-z",
        "--get-regexp", r"^submodule\..*\.path$"])?;
    if !output.status.success() {
        return Ok(std::collections::HashMap::new());
    }
    let data = std::str::from_utf8(&output.stdout)
        .map_err(|error| AppError::Git(format!("Could not read submodule names: {error}")))?;
    Ok(data.split_terminator('\0').filter_map(|record| {
        let (key, path) = record.split_once('\n')?;
        let name = key.strip_prefix("submodule.")?.strip_suffix(".path")?;
        Some((path.to_owned(), name.to_owned()))
    }).collect())
}

pub fn checkout_submodule_changes(path: &str, reference: &str) -> AppResult<Vec<CheckoutSubmoduleChange>> {
    let root = std::path::Path::new(path);
    let config = read_git(root, &["config", "--type=bool", "--get", "submodule.recurse"])?;
    if config.status.code() == Some(1) || String::from_utf8_lossy(&config.stdout).trim() == "false" {
        return Ok(Vec::new());
    }
    if !config.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&config.stderr).trim().into()));
    }

    let index = read_git(root, &["ls-files", "--stage", "-z"])?;
    if !index.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&index.stderr).trim().into()));
    }
    let links = String::from_utf8_lossy(&index.stdout);
    let mut links = links.split('\0').filter_map(|entry| {
        let (info, name) = entry.split_once('\t')?;
        let (oid, stage) = info.strip_prefix("160000 ")?.split_once(' ')?;
        (stage == "0").then_some((name, oid))
    }).peekable();
    if links.peek().is_none() {
        return Ok(Vec::new());
    }

    let to = read_git(root, &["rev-parse", "--verify", "--end-of-options", &format!("{reference}^{{tree}}")])?;
    let unresolved = !to.status.success();
    let mut targets = std::collections::HashMap::new();
    let tree;
    if !unresolved {
        tree = read_git(root, &["ls-tree", "-r", "-z", String::from_utf8_lossy(&to.stdout).trim()])?;
        if !tree.status.success() {
            return Err(AppError::Git(String::from_utf8_lossy(&tree.stderr).trim().into()));
        }
        let text = std::str::from_utf8(&tree.stdout)
            .map_err(|error| AppError::Git(format!("Could not read checkout paths: {error}")))?;
        for entry in text.split('\0') {
            if let Some((info, name)) = entry.split_once('\t') {
                if let Some(oid) = info.strip_prefix("160000 commit ") {
                    targets.insert(name, oid);
                }
            }
        }
    }

    // Checkout carries an index entry across when neither branch changes that
    // path, including when a different gitlink is already staged there.
    let changed_paths = if unresolved {
        None
    } else {
        let target_tree = std::str::from_utf8(&to.stdout)
            .map_err(|error| AppError::Git(format!("Could not read checkout target: {error}")))?;
        let diff = read_git(root, &[
            "diff-tree", "-r", "--no-renames", "--ignore-submodules=none",
            "--name-only", "-z", "HEAD", target_tree.trim(), "--",
        ])?;
        diff.status.success().then_some(diff.stdout)
    };
    let changed_paths = changed_paths.as_deref().map(|paths| {
        paths.split(|byte| *byte == 0).collect::<std::collections::HashSet<_>>()
    });

    let mut changes = Vec::new();
    for (name, indexed) in links {
        if changed_paths.as_ref().is_some_and(|paths| !paths.contains(name.as_bytes())) {
            continue;
        }
        let directory = root.join(name);
        if !directory.join(".git").exists() {
            continue;
        }
        let head = read_git(&directory, &["rev-parse", "--verify", "HEAD"])?;
        if !head.status.success() {
            return Err(AppError::Git(format!("Could not read HEAD in submodule '{name}'")));
        }
        let current = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        let target = targets.get(name).copied();
        if current != indexed && target.is_none_or(|oid| oid != current && oid != indexed) {
            changes.push(CheckoutSubmoduleChange {
                path: name.to_owned(),
                current,
                indexed: indexed.to_owned(),
                target: target.map(str::to_owned),
                preserve_name: None,
            });
        }
    }
    if changes.iter().any(|change| change.target.is_some()) {
        let source_names = submodule_names(root, "HEAD")?;
        let target_names = submodule_names(root, String::from_utf8_lossy(&to.stdout).trim())?;
        for change in &mut changes {
            if change.target.is_some() {
                change.preserve_name = source_names.get(&change.path)
                    .filter(|name| target_names.get(&change.path) == Some(*name))
                    .cloned();
            }
        }
    }
    Ok(changes)
}

pub(super) fn run_checkout(
    path: &str, args: &[&str], changes: &[CheckoutSubmoduleChange], stage_submodules: bool,
) -> AppResult<()> {
    if !stage_submodules {
        return super::ops::run(path, args, false);
    }
    if changes.is_empty() || changes.iter().any(|change| change.preserve_name.is_none()) {
        return Err(AppError::Git("The checkout can no longer preserve and stage all affected submodules".into()));
    }
    let configs = changes.iter().filter_map(|change| change.preserve_name.as_ref())
        .map(|name| format!("submodule.{name}.active=false")).collect::<Vec<_>>();
    let mut command = Vec::with_capacity(configs.len() * 2 + args.len());
    for config in &configs {
        command.extend(["-c", config.as_str()]);
    }
    command.extend_from_slice(args);
    super::ops::run(path, &command, false)?;
    for change in changes {
        let head = read_git(&std::path::Path::new(path).join(&change.path), &["rev-parse", "--verify", "HEAD"])?;
        if !head.status.success() || String::from_utf8_lossy(&head.stdout).trim() != change.current {
            return Err(AppError::Git(format!("Checkout completed, but '{}' changed before its commit could be staged", change.path)));
        }
    }
    super::stage::run_with_pathspecs(path, &["--literal-pathspecs", "add"], changes.iter().map(|change| change.path.as_str()))
        .map_err(|error| AppError::Git(format!("Checkout completed, but submodule staging failed: {error}")))
}

fn run(path: &str, args: &[&str], network: bool) -> AppResult<()> {
    let mut cmd = repo_git_command(path);
    cmd.args(args);
    if network {
        cmd.env("GIT_TERMINAL_PROMPT", "0");
    }
    let out = cmd.output().map_err(|e| AppError::Git(format!("git: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let outp = String::from_utf8_lossy(&out.stdout);
        return Err(AppError::Git(
            format!("{}\n{}", err.trim(), outp.trim()).trim().to_string(),
        ));
    }
    Ok(())
}

/// Update submodules (fetches from remote). `init` adds `--init`; a `sub` path
/// limits it to one submodule, otherwise all are updated.
pub fn submodule_update(path: &str, sub: Option<&str>, init: bool) -> AppResult<()> {
    let mut args = vec!["submodule", "update"];
    if init {
        args.push("--init");
    }
    if let Some(s) = sub {
        args.push("--");
        args.push(s);
    }
    run(path, &args, true)
}

/// Sync submodule remote URLs from .gitmodules into the working config.
pub fn submodule_sync(path: &str) -> AppResult<()> {
    run(path, &["submodule", "sync"], false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn g(dir: &Path, args: &[&str]) {
        let output = repo_git_command(dir).args(args).output().unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}", String::from_utf8_lossy(&output.stderr)
        );
    }

    fn init_repo(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        g(dir, &["init", "-q"]);
        g(dir, &["config", "user.email", "t@t"]);
        g(dir, &["config", "user.name", "t"]);
        g(dir, &["config", "protocol.file.allow", "always"]);
    }

    #[test]
    fn list_init_and_status() {
        let base = std::env::temp_dir().join(format!("gitmage-sm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let upstream = base.join("upstream");
        let super_ = base.join("super");

        // Upstream repo that becomes the submodule.
        init_repo(&upstream);
        std::fs::write(upstream.join("lib.txt"), "v1\n").unwrap();
        g(&upstream, &["add", "."]);
        g(&upstream, &["commit", "-q", "-m", "lib v1"]);

        // Superproject embeds it under `vendor/lib (shared)`.
        init_repo(&super_);
        std::fs::write(super_.join("main.txt"), "app\n").unwrap();
        g(&super_, &["add", "."]);
        g(&super_, &["commit", "-q", "-m", "app"]);
        g(
            &super_,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                upstream.to_str().unwrap(),
                "vendor/lib (shared)",
            ],
        );
        g(&super_, &["commit", "-q", "-m", "add submodule"]);

        let p = super_.to_str().unwrap();
        let subs = submodule_list(p).unwrap();
        assert_eq!(subs.len(), 1, "one submodule");
        assert_eq!(subs[0].path, "vendor/lib (shared)");
        assert_eq!(subs[0].status, "ok", "checked-out submodule is ok");

        // Deinit → uninitialized marker ('-').
        g(&super_, &["submodule", "deinit", "-f", "vendor/lib (shared)"]);
        let subs = submodule_list(p).unwrap();
        assert_eq!(subs[0].status, "uninitialized");

        // Re-init via our update path.
        submodule_update(p, Some("vendor/lib (shared)"), true).unwrap();
        assert_eq!(submodule_list(p).unwrap()[0].status, "ok");

        let module = super_.join("vendor/lib (shared)");
        g(&super_, &["branch", "unchanged"]);
        g(&module, &["config", "user.email", "t@t"]);
        g(&module, &["config", "user.name", "t"]);
        g(&module, &["commit", "--allow-empty", "-m", "target"]);
        g(&super_, &["checkout", "-b", "changed"]);
        g(&super_, &["add", "vendor/lib (shared)"]);
        g(&super_, &["commit", "-m", "change gitlink"]);
        g(&super_, &["checkout", "unchanged"]);
        g(&module, &["commit", "--allow-empty", "-m", "local detached commit"]);
        assert!(autostash_submodules(p, "merge.autostash").unwrap().is_empty());
        g(&super_, &["config", "merge.autostash", "true"]);
        let autostash = autostash_submodules(p, "merge.autostash").unwrap();
        assert_eq!(autostash.len(), 1);
        assert_eq!(autostash[0].path, "vendor/lib (shared)");
        assert_ne!(autostash[0].current, autostash[0].indexed);
        assert_eq!(autostash_submodules(p, "pull.autostash").unwrap(), autostash);
        g(&super_, &["config", "pull.autostash", "false"]);
        assert!(autostash_submodules(p, "pull.autostash").unwrap().is_empty());
        g(&super_, &["config", "--unset", "pull.autostash"]);
        g(&super_, &["config", "--unset", "merge.autostash"]);
        assert!(checkout_submodule_changes(p, "changed").unwrap().is_empty());
        g(&super_, &["config", "submodule.recurse", "true"]);

        assert!(checkout_submodule_changes(p, "unchanged").unwrap().is_empty());
        let changes = checkout_submodule_changes(p, "changed").unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].path, "vendor/lib (shared)");
        assert_ne!(changes[0].target.as_deref(), Some(changes[0].current.as_str()));

        let other = read_git(&module, &["commit-tree", "HEAD^{tree}", "-m", "Other staged commit"]).unwrap();
        assert!(other.status.success());
        let other = std::str::from_utf8(&other.stdout).unwrap().trim();
        let set_gitlink = |sha: &str| {
            let entry = format!("160000,{sha},vendor/lib (shared)");
            g(&super_, &["update-index", "--cacheinfo", &entry]);
        };
        set_gitlink(other);
        g(&super_, &["branch", "same-gitlink"]);
        assert!(checkout_submodule_changes(p, "same-gitlink").unwrap().is_empty());
        assert!(super::super::checkout_confirmed(p, "same-gitlink", None, false).unwrap().is_empty());
        let head = read_git(&module, &["rev-parse", "HEAD"]).unwrap();
        assert_eq!(std::str::from_utf8(&head.stdout).unwrap().trim(), changes[0].current);
        let updated = checkout_submodule_changes(p, "changed").unwrap();
        assert_eq!(updated[0].current, changes[0].current);
        assert_eq!(updated[0].target, changes[0].target);
        assert_eq!(updated[0].indexed, other);
        assert_ne!(updated, changes);
        set_gitlink(&changes[0].indexed);

        assert!(changes[0].preserve_name.is_some());
        assert!(super::super::checkout_confirmed(p, "changed", Some(&changes), true).unwrap().is_empty());
        let staged = read_git(&super_, &["rev-parse", ":vendor/lib (shared)"]).unwrap();
        assert_eq!(std::str::from_utf8(&staged.stdout).unwrap().trim(), changes[0].current);
        let retained = read_git(&module, &["rev-parse", "HEAD"]).unwrap();
        assert_eq!(std::str::from_utf8(&retained.stdout).unwrap().trim(), changes[0].current);
        g(&super_, &["restore", "--staged", "--", "vendor/lib (shared)"]);
        g(&super_, &["switch", "--no-recurse-submodules", "unchanged"]);

        std::fs::write(super_.join("main.txt"), "stash this\n").unwrap();
        super::super::stash_save(p, Some("superproject change"), false).unwrap();
        assert_eq!(checkout_submodule_changes(p, "changed").unwrap(), changes);
        assert_eq!(crate::git::read_test_text(super_.join("main.txt")), "app\n");

        // A recursive merge with Git's autostash must keep the detached
        // submodule commit and restore the superproject's unstaged edit.
        g(&super_, &["switch", "-c", "autostash-fixture"]);
        g(&super_, &["config", "merge.autoStash", "true"]);
        std::fs::write(super_.join("main.txt"), "autostash this\n").unwrap();
        super::super::merge(p, "changed").unwrap();
        let head = read_git(&module, &["rev-parse", "HEAD"]).unwrap();
        assert_eq!(String::from_utf8_lossy(&head.stdout).trim(), changes[0].current);
        assert_eq!(crate::git::read_test_text(super_.join("main.txt")), "autostash this\n");
        g(&super_, &["config", "submodule.recurse", "false"]);
        g(&super_, &["switch", "unchanged"]);
        g(&super_, &["restore", "main.txt"]);

        // sync should not error on a healthy tree.
        submodule_sync(p).unwrap();

        use super::super::{gitflow_finish, gitflow_init, gitflow_set_update_submodules, gitflow_start};
        g(&super_, &["config", "submodule.recurse", "false"]);
        gitflow_init(p).unwrap();
        g(&super_, &["branch", "-f", "develop", "changed"]);
        gitflow_set_update_submodules(p, true).unwrap();
        assert!(gitflow_start(p, "feature", "update-submodule").is_err());
        let target = changes[0].target.as_deref().unwrap();
        g(&module, &["update-ref", "refs/remotes/origin/fixture", target]);
        g(&module, &["checkout", "--detach", &format!("{target}^")]);
        gitflow_start(p, "feature", "update-submodule").unwrap();
        assert_eq!(submodule_list(p).unwrap()[0].status, "ok");
        assert_eq!(submodule_list(p).unwrap()[0].sha, target);
        g(&super_, &["checkout", "develop"]);
        g(&module, &["commit", "--allow-empty", "-m", "advance on develop"]);
        g(&module, &["update-ref", "refs/remotes/origin/fixture", "HEAD"]);
        g(&super_, &["add", "vendor/lib (shared)"]);
        g(&super_, &["commit", "-m", "advance submodule"]);
        g(&super_, &["checkout", "feature/update-submodule"]);
        g(&module, &["checkout", "--detach", target]);
        std::fs::write(super_.join("feature"), "feature\n").unwrap();
        g(&super_, &["add", "feature"]);
        g(&super_, &["commit", "-m", "feature change"]);
        gitflow_finish(p, "feature", "update-submodule").unwrap();
        let updated = submodule_list(p).unwrap();
        assert_eq!(updated[0].status, "ok");
        assert_ne!(updated[0].sha, target);

        gitflow_start(p, "feature", "keep-local-submodules").unwrap();
        let previous_link = updated[0].sha.clone();
        g(&super_, &["switch", "develop"]);
        std::fs::write(module.join("lib.txt"), "develop library edit\n").unwrap();
        g(&module, &["commit", "-am", "Change library on develop"]);
        let new_head = read_git(&module, &["rev-parse", "HEAD"]).unwrap();
        let new_link = std::str::from_utf8(&new_head.stdout).unwrap().trim();
        g(&super_, &["add", "--", "vendor/lib (shared)"]);
        g(&super_, &["-c", "protocol.file.allow=always", "submodule", "add", upstream.to_str().unwrap(), "occupied"]);
        g(&super_, &["commit", "-m", "Update and add submodules on develop"]);
        g(&super_, &["switch", "feature/keep-local-submodules"]);
        g(&module, &["switch", "--detach", &previous_link]);
        std::fs::write(module.join("lib.txt"), "local library edit\n").unwrap();
        std::fs::remove_file(super_.join("occupied/.git")).unwrap();
        std::fs::write(super_.join("occupied/local.txt"), "local folder\n").unwrap();
        std::fs::write(super_.join("main.txt"), "feature change\n").unwrap();
        g(&super_, &["commit", "-m", "Feature change", "--", "main.txt"]);
        g(&super_, &["config", "submodule.recurse", "true"]);

        gitflow_finish(p, "feature", "keep-local-submodules").unwrap();
        let linked = read_git(&super_, &["rev-parse", "HEAD:vendor/lib (shared)"]).unwrap();
        assert_eq!(std::str::from_utf8(&linked.stdout).unwrap().trim(), new_link);
        let retained = read_git(&module, &["rev-parse", "HEAD"]).unwrap();
        assert_eq!(std::str::from_utf8(&retained.stdout).unwrap().trim(), previous_link);
        assert_eq!(crate::git::read_test_text(module.join("lib.txt")), "local library edit\n");
        assert_eq!(crate::git::read_test_text(super_.join("occupied/local.txt")), "local folder\n");
        assert!(!super_.join("occupied/.git").exists());

        g(&module, &["restore", "lib.txt"]);
        g(&module, &["switch", "--detach", new_link]);
        gitflow_start(p, "feature", "keep-detached-commit").unwrap();
        g(&module, &["commit", "--allow-empty", "-m", "Unstaged detached library commit"]);
        let detached = read_git(&module, &["rev-parse", "HEAD"]).unwrap().stdout;
        g(&super_, &["commit", "--allow-empty", "-m", "Finish feature with detached library commit"]);
        gitflow_finish(p, "feature", "keep-detached-commit").unwrap();
        assert_eq!(read_git(&module, &["rev-parse", "HEAD"]).unwrap().stdout, detached);
        assert_eq!(
            std::str::from_utf8(&read_git(&super_, &["rev-parse", "HEAD:vendor/lib (shared)"]).unwrap().stdout).unwrap().trim(),
            new_link,
        );

        g(&module, &["switch", "--detach", new_link]);
        gitflow_start(p, "feature", "rebase-detached-commit").unwrap();
        std::fs::write(super_.join("main.txt"), "feature rebase edit\n").unwrap();
        g(&super_, &["commit", "-m", "Change feature during rebase", "--", "main.txt"]);
        g(&super_, &["switch", "--no-recurse-submodules", "develop"]);
        std::fs::write(super_.join("main.txt"), "develop rebase edit\n").unwrap();
        g(&super_, &["commit", "-m", "Advance develop during rebase", "--", "main.txt"]);
        g(&super_, &["switch", "--no-recurse-submodules", "feature/rebase-detached-commit"]);
        g(&module, &["commit", "--allow-empty", "-m", "Library commit during feature rebase"]);
        let detached = read_git(&module, &["rev-parse", "HEAD"]).unwrap().stdout;
        g(&super_, &["add", "--", "vendor/lib (shared)"]);
        assert!(super::super::gitflow_finish_rebased_feature(p, "rebase-detached-commit").is_err());
        g(&super_, &["restore", "--staged", "--", "vendor/lib (shared)"]);
        super::super::gitflow_finish_rebased_feature(p, "rebase-detached-commit").unwrap();
        assert!(super::super::stack_rebase_pending(p).unwrap());
        super::super::write_resolution(p, "main.txt", "rebase resolved\n").unwrap();
        super::super::continue_stack_rebase(p).unwrap().unwrap();
        assert_eq!(read_git(&module, &["rev-parse", "HEAD"]).unwrap().stdout, detached);
        assert_eq!(crate::git::read_test_text(super_.join("main.txt")), "rebase resolved\n");
        super::super::undo(p).unwrap();
        assert_eq!(read_git(&module, &["rev-parse", "HEAD"]).unwrap().stdout, detached);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn empty_repo_has_no_submodules() {
        let dir = std::env::temp_dir().join(format!("gitmage-sm-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        init_repo(&dir);
        assert!(submodule_list(dir.to_str().unwrap()).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
