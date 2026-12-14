//! Branch + remote operations (SPEC §6.4): checkout, create branch, fetch,
//! pull, push. Network ops rely on the system credential helper / SSH agent
//! and disable interactive prompts so they fail fast instead of hanging.

use crate::git::cmd::{git_command, repo_git_command};

use crate::error::{AppError, AppResult};
use crate::forge::azure_devops::{GitCredential as AzureGitCredential, GIT_AUTH_CONFIG};
use crate::model::{BranchList, LocalBranch, RebaseCommit};

const US: char = '\u{1f}';

#[derive(Default)]
pub struct NetworkCredentials {
    pub github: Option<String>,
    pub gitlab: Option<String>,
    pub azure_devops: Option<AzureGitCredential>,
}

pub enum CloneCredential {
    GitHub(String),
    GitLab(String),
    Bitbucket(String),
    AzureDevOps(AzureGitCredential),
}

pub(super) fn run(path: &str, args: &[&str], network: bool) -> AppResult<()> {
    run_with_credentials(path, args, network, &NetworkCredentials::default())
}

fn configure_https_credential(
    command: &mut std::process::Command,
    host: &str,
    username: &str,
    token_env: &str,
    token: &str,
) {
    if username.contains(['\r', '\n']) || token.contains(['\r', '\n']) {
        return;
    }
    let username_env = format!("{token_env}_USER");
    let expected_host_env = format!("{token_env}_HOST");
    let expected_port_env = format!("{token_env}_HOST_PORT");
    let authority = match reqwest::Url::parse(&format!("https://{host}")) {
        Ok(url) if url.username().is_empty() && url.password().is_none()
            && url.path() == "/" && url.query().is_none() && url.fragment().is_none() => url,
        _ => return,
    };
    let Some(hostname) = authority.host_str() else { return };
    let Some(port) = authority.port_or_known_default() else { return };
    let host_port = format!("{hostname}:{port}");
    let host_without_default_port = if port == 443 { hostname } else { &host_port };
    let helper = format!(r#"!f() {{
        test "$1" = get || return 0
        protocol= host=
        while IFS= read -r line && test -n "$line"; do
            case "$line" in
                protocol=*) protocol=${{line#protocol=}} ;;
                host=*) host=${{line#host=}} ;;
            esac
        done
        if test "$protocol" = https && {{ test "$host" = "${expected_host_env}" || test "$host" = "${expected_port_env}"; }}; then
            printf 'username=%s\npassword=%s\n\n' "${username_env}" "${token_env}"
        fi
    }}; f"#);
    let setting = format!("credential.{}.helper", authority.origin().ascii_serialization());
    command.arg("-c").arg(format!("{setting}="))
        .arg("-c").arg(format!("{setting}={helper}"))
        .env(token_env, token)
        .env(username_env, username)
        .env(expected_host_env, host_without_default_port)
        .env(expected_port_env, host_port);
}

fn configure_bitbucket_credential(command: &mut std::process::Command, token: &str) {
    configure_https_credential(
        command, "bitbucket.org", "x-bitbucket-api-token-auth", "GITMAGE_BITBUCKET_TOKEN", token,
    );
}

fn configure_azure_credential(command: &mut std::process::Command, credential: &AzureGitCredential) {
    let scope = &credential.url;
    command
        .arg("-c").arg(format!("http.{scope}.extraHeader="))
        .arg(format!("--config-env=http.{scope}.extraHeader=GITMAGE_AZURE_AUTH"))
        .arg("-c").arg(format!("http.{scope}.followRedirects=false"))
        .env("GITMAGE_AZURE_AUTH", format!("Authorization: Bearer {}", credential.token));
}

pub(super) fn git_command_with_credentials(
    path: &str,
    network: bool,
    credentials: &NetworkCredentials,
) -> AppResult<std::process::Command> {
    let mut cmd = repo_git_command(path);
    if let Some(url) = crate::forge::remote_url(path).filter(|_| network) {
        configure_stored_https(&mut cmd, &url);
    }
    if let Some(token) = credentials.github.as_deref() {
        configure_https_credential(&mut cmd, "github.com", "x-access-token", "GITMAGE_GITHUB_TOKEN", token);
    }
    if let Some(token) = credentials.gitlab.as_deref() {
        configure_https_credential(&mut cmd, "gitlab.com", "oauth2", "GITMAGE_GITLAB_TOKEN", token);
    }
    if let Some(credential) = &credentials.azure_devops {
        configure_azure_credential(&mut cmd, credential);
    }
    if network {
        crate::forge::bitbucket_ssh::configure(&mut cmd, Some(path));
        let bitbucket = crate::forge::bitbucket::git_token(path)?;
        if let Some(token) = bitbucket.as_deref() {
            configure_bitbucket_credential(&mut cmd, token);
        }
        // Never block on a TTY prompt or a merge editor in a headless process.
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        cmd.env("GIT_EDITOR", "true");
        if let Some((host, user, token)) = crate::forge::https_token(path)
            .filter(|(_, user, _)| bitbucket.is_none() || *user != "x-token-auth")
        {
            configure_https_credential(&mut cmd, &host, user, "GITMAGE_FORGE_PAT", &token);
        }
        configure_ssh_passphrase(&mut cmd, path);
    }
    Ok(cmd)
}

pub(super) fn run_with_credentials(path: &str, args: &[&str], network: bool, credentials: &NetworkCredentials) -> AppResult<()> {
    let mut cmd = git_command_with_credentials(path, network, credentials)?;
    cmd.args(args);
    let out = cmd
        .output()
        .map_err(|e| AppError::Git(format!("git: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let outp = String::from_utf8_lossy(&out.stdout);
        let msg = format!("{}\n{}", err.trim(), outp.trim());
        return Err(AppError::Git(msg.trim().to_string()));
    }
    Ok(())
}

fn configure_ssh_passphrase(cmd: &mut std::process::Command, path: &str) {
    let Some((_, pass)) = ssh_passphrase_for(path) else { return };
    let Some(helper) = ssh_askpass_helper() else { return };
    cmd.env("SSH_ASKPASS", helper)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("GITMAGE_SSH_PASS", pass);
    if std::env::var_os("DISPLAY").is_none() {
        cmd.env("DISPLAY", ":0");
    }
}

fn stored_https_url(url: &str) -> Option<reqwest::Url> {
    reqwest::Url::parse(url).ok().filter(|url| url.scheme() == "https")
}

fn configure_stored_https(cmd: &mut std::process::Command, url: &str) {
    let Some(url) = stored_https_url(url) else { return };
    let Some(host) = url.host_str() else { return };
    if let Some((user, secret)) = crate::creds::get_https(host) {
        let origin = url.origin().ascii_serialization();
        if let Some(authority) = origin.strip_prefix("https://") {
            configure_https_credential(cmd, authority, &user, "GITMAGE_STORED_HTTPS", &secret);
        }
    }
}

/// (key_path, passphrase) when the repo's SSH remote uses a key (from
/// core.sshCommand's `-i`) whose passphrase we have stored; else None.
fn ssh_passphrase_for(path: &str) -> Option<(String, String)> {
    let (_, scheme) = crate::forge::remote_host_scheme(path)?;
    if scheme != "ssh" {
        return None;
    }
    let key = ssh_key_from_config(path)?;
    let pass = crate::creds::get_ssh_passphrase(&key)?;
    Some((key, pass))
}

/// The `-i <path>` key out of the repo's core.sshCommand, if configured.
pub fn ssh_key_from_config(path: &str) -> Option<String> {
    let out = repo_git_command(path)
        .args(["config", "--get", "core.sshCommand"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let cmd = String::from_utf8_lossy(&out.stdout);
    let mut toks = cmd.split_whitespace();
    while let Some(t) = toks.next() {
        if t == "-i" {
            return toks.next().map(|s| s.trim_matches(['"', '\'']).to_string());
        }
        if let Some(rest) = t.strip_prefix("-i") {
            if !rest.is_empty() {
                return Some(rest.trim_matches(['"', '\'']).to_string());
            }
        }
    }
    None
}

/// A tiny SSH_ASKPASS helper that echoes the passphrase from the environment.
/// The secret lives only in the env passed to the git/ssh child, not the script.
fn ssh_askpass_helper() -> Option<String> {
    let p = std::env::temp_dir().join("gitmage-ssh-askpass.sh");
    std::fs::write(&p, "#!/bin/sh\nprintf '%s' \"$GITMAGE_SSH_PASS\"\n").ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).ok()?;
    }
    Some(p.to_string_lossy().into_owned())
}

/// Clone `url` into the new directory `dir` (network). Auth relies on the
/// system credential helper, a connected provider or the SSH agent.
pub fn clone(url: &str, dir: &str, credential: Option<&CloneCredential>) -> AppResult<()> {
    let mut cmd = git_command();
    crate::forge::bitbucket_ssh::configure(&mut cmd, None);
    let remote = match credential {
        Some(CloneCredential::GitHub(token)) => {
            configure_https_credential(&mut cmd, "github.com", "x-access-token", "GITMAGE_GITHUB_TOKEN", token);
            url
        }
        Some(CloneCredential::GitLab(token)) => {
            configure_https_credential(&mut cmd, "gitlab.com", "oauth2", "GITMAGE_GITLAB_TOKEN", token);
            url
        }
        Some(CloneCredential::Bitbucket(token)) => {
            configure_bitbucket_credential(&mut cmd, token);
            url
        }
        Some(CloneCredential::AzureDevOps(credential)) => {
            configure_azure_credential(&mut cmd, credential);
            credential.url.as_str()
        }
        None => url,
    };
    cmd.arg("clone");
    match credential {
        Some(CloneCredential::Bitbucket(_)) => {
            cmd.arg("--config").arg(format!("{}=true", crate::forge::bitbucket::PERSONAL_GIT_AUTH_CONFIG));
        }
        Some(CloneCredential::AzureDevOps(_)) => {
            cmd.arg("--config").arg(format!("{GIT_AUTH_CONFIG}={remote}"));
        }
        Some(CloneCredential::GitHub(_) | CloneCredential::GitLab(_)) | None => {}
    }
    cmd.args(["--", remote, dir]);
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    if credential.is_none() {
        configure_stored_https(&mut cmd, url);
    }
    let out = cmd
        .output()
        .map_err(|e| AppError::Git(format!("git: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::Git(err.trim().to_string()));
    }
    Ok(())
}

/// Initialize a new repository at `dir` (creating it if needed) with `main` as
/// the initial branch.
pub fn init(dir: &str) -> AppResult<()> {
    std::fs::create_dir_all(dir).map_err(|e| AppError::Git(format!("mkdir: {e}")))?;
    let out = repo_git_command(dir)
        .args(["init", "-q", "-b", "main"])
        .output()
        .map_err(|e| AppError::Git(format!("git: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::Git(err.trim().to_string()));
    }
    Ok(())
}

fn checkout(path: &str, refname: &str) -> AppResult<()> {
    run(path, &["checkout", refname], false)
}

pub fn checkout_confirmed(
    path: &str, refname: &str, confirmed: Option<&[super::CheckoutSubmoduleChange]>, stage_submodules: bool,
) -> AppResult<Vec<super::CheckoutSubmoduleChange>> {
    let changes = super::checkout_submodule_changes(path, refname)?;
    if !changes.is_empty() && confirmed != Some(changes.as_slice()) {
        return Ok(changes);
    }
    if stage_submodules {
        super::submodule::run_checkout(path, &["checkout", refname], &changes, true)?;
    } else {
        checkout(path, refname)?;
    }
    Ok(Vec::new())
}

pub fn checkout_tracking_branch(
    path: &str,
    branch: &str,
    remote_branch: &str,
    confirmed: Option<&[super::CheckoutSubmoduleChange]>,
    stage_submodules: bool,
) -> AppResult<Vec<super::CheckoutSubmoduleChange>> {
    let source = format!("refs/remotes/{remote_branch}");
    let local = format!("refs/heads/{branch}");
    for reference in [&source, &local] {
        run(path, &["check-ref-format", reference], false)?;
    }

    run(path, &["check-ref-format", "--branch", branch], false)?;
    let remotes = git_output(path, &["remote"])?;
    let (remote, remote_head) = remotes.lines()
        .filter_map(|remote| remote_branch.strip_prefix(remote)?.strip_prefix('/').map(|head| (remote, head)))
        .max_by_key(|(remote, _)| remote.len())
        .ok_or_else(|| AppError::Git(format!("No remote is configured for {remote_branch}")))?;
    let remote_key = format!("branch.{branch}.remote");
    let merge_key = format!("branch.{branch}.merge");
    let merge_ref = format!("refs/heads/{remote_head}");
    let existing = ref_commit(path, &local);
    let target = if let Some(commit) = &existing {
        let config = |key| git_output(path, &["config", "--get", key]).ok();
        if config(&remote_key).as_deref() != Some(remote)
            || config(&merge_key).as_deref() != Some(merge_ref.as_str())
        {
            return Err(AppError::Git(format!(
                "Local branch {branch} already exists and does not track {remote_branch}",
            )));
        }
        commit.clone()
    } else {
        ref_commit(path, &source)
            .ok_or_else(|| AppError::Git(format!("Remote branch {remote_branch} is no longer available")))?
    };

    let changes = super::checkout_submodule_changes(path, &target)?;
    if !changes.is_empty() && confirmed != Some(changes.as_slice()) {
        return Ok(changes);
    }
    if existing.is_some() {
        super::submodule::run_checkout(path, &["switch", "--no-guess", "--", branch], &changes, stage_submodules)?;
    } else {
        super::submodule::run_checkout(path, &["switch", "--no-track", "-c", branch, "--", &target], &changes, stage_submodules)?;
        // Git's automatic tracking can match multiple fetch refspecs when remote names overlap.
        let configure_upstream = || {
            run(path, &["config", "--local", &remote_key, remote], false)?;
            run(path, &["config", "--local", &merge_key, &merge_ref], false)
        };
        configure_upstream().map_err(|error| AppError::Git(format!(
            "Checked out {branch}, but could not configure its upstream: {error}",
        )))?;
    }
    Ok(Vec::new())
}

pub fn create_branch(path: &str, name: &str, checkout: bool) -> AppResult<()> {
    if checkout {
        run(path, &["checkout", "-b", name], false)
    } else {
        run(path, &["branch", name], false)
    }
}

pub fn fetch(path: &str, remote: Option<&str>, credentials: &NetworkCredentials) -> AppResult<()> {
    let args = match remote {
        Some(name) => {
            if !super::remotes::remote_list(path)?.iter().any(|remote| remote.name == name) {
                return Err(AppError::Git(format!("Remote {name} is no longer configured")));
            }
            vec!["fetch", "--prune", "--", name]
        }
        None => vec!["fetch", "--all", "--prune"],
    };
    run_with_credentials(path, &args, true, credentials)
}

fn pull_checkout_ref(number: i64, sha: &str) -> AppResult<String> {
    if number <= 0 || !matches!(sha.len(), 40 | 64) || !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(AppError::Git("Expected a pull request number and its reviewed HEAD commit".into()));
    }
    Ok(format!("refs/gitmage/pulls/{number}/{sha}"))
}

fn ref_commit(path: &str, reference: &str) -> Option<String> {
    let output = repo_git_command(path).args(["rev-parse", "--verify", "--end-of-options", &format!("{reference}^{{commit}}")])
        .output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub fn fetch_pull_head(
    path: &str, remote: &str, number: i64, sha: &str, credentials: &NetworkCredentials,
) -> AppResult<()> {
    let reference = pull_checkout_ref(number, sha)?;
    let staging = tempfile::Builder::new().prefix("pull-").tempdir()?;
    let name = staging.path().file_name().and_then(std::ffi::OsStr::to_str)
        .ok_or_else(|| AppError::Git("Could not allocate a temporary pull request ref".into()))?;
    let incoming = format!("refs/gitmage/incoming/{name}");
    let refspec = format!("refs/pull/{number}/head:{incoming}");
    let result = (|| {
        run_with_credentials(path, &[
            "fetch", "--no-tags", "--no-write-fetch-head", "--no-recurse-submodules",
            "--refmap=", "--", remote, &refspec,
        ], true, credentials)?;
        if ref_commit(path, &incoming).as_deref() != Some(sha) {
            return Err(AppError::Git("The pull request HEAD changed. Refresh the pull request before checking it out".into()));
        }
        run(path, &["update-ref", &reference, sha], false)
    })();
    let cleanup = run(path, &["update-ref", "-d", &incoming], false);
    result.and(cleanup)
}

pub fn diff_pull_commits(
    path: &str, remote: &str, number: i64, base: &str, head: &str,
    credentials: &NetworkCredentials,
) -> AppResult<String> {
    // Validate provider data before it can enter any refspec or revision range.
    pull_checkout_ref(number, base)?;
    pull_checkout_ref(number, head)?;
    let base_ref = format!("refs/gitmage/pull-bases/{number}/{base}");
    if ref_commit(path, head).as_deref() != Some(head) {
        fetch_pull_head(path, remote, number, head, credentials)?;
    }
    if ref_commit(path, base).as_deref() != Some(base) {
        let refspec = format!("+{base}:{base_ref}");
        run_with_credentials(
            path,
            &["fetch", "--no-tags", "--no-write-fetch-head", "--no-recurse-submodules", "--refmap=", "--", remote, &refspec],
            true,
            credentials,
        )?;
        if ref_commit(path, &base_ref).as_deref() != Some(base) {
            return Err(AppError::Git("The pull request base commit could not be verified".into()));
        }
    }
    let comparison = format!("{base}...{head}");
    let result = repo_git_command(path).args([
        "diff", "--no-color", "--no-ext-diff", "--no-textconv", "--find-renames", &comparison, "--",
    ]).output()?;
    if !result.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&result.stderr).trim().into()));
    }
    Ok(String::from_utf8_lossy(&result.stdout).into_owned())
}

pub fn checkout_pull_head(
    path: &str,
    number: i64,
    sha: &str,
    branch: &str,
    confirmed: Option<&[super::CheckoutSubmoduleChange]>,
    stage_submodules: bool,
) -> AppResult<Vec<super::CheckoutSubmoduleChange>> {
    let reference = pull_checkout_ref(number, sha)?;
    if ref_commit(path, &reference).as_deref() != Some(sha) {
        return Err(AppError::Git("Fetch the reviewed pull request HEAD before checking it out".into()));
    }
    if branch.starts_with('-') || branch == "HEAD" || branch.is_empty() {
        return Err(AppError::Git("Enter a valid local branch name".into()));
    }
    let local = format!("refs/heads/{branch}");
    run(path, &["check-ref-format", &local], false)?;
    let existing = ref_commit(path, &local);
    if existing.as_deref().is_some_and(|tip| tip != sha) {
        return Err(AppError::Git(format!("Local branch '{branch}' points to different commits. Choose another name")));
    }

    let changes = super::checkout_submodule_changes(path, sha)?;
    if !changes.is_empty() && confirmed != Some(changes.as_slice()) {
        return Ok(changes);
    }
    if existing.is_some() {
        super::submodule::run_checkout(path, &["switch", "--no-guess", "--", branch], &changes, stage_submodules)?;
    } else {
        super::submodule::run_checkout(path, &["switch", "--no-track", "-c", branch, sha], &changes, stage_submodules)?;
    }
    Ok(Vec::new())
}

fn run_and_refresh_lfs(path: &str, args: &[&str], network: bool) -> AppResult<()> {
    run_then_refresh_lfs(path, || run(path, args, network))
}

fn run_then_refresh_lfs(path: &str, operation: impl FnOnce() -> AppResult<()>) -> AppResult<()> {
    run_then_refresh_lfs_with_credentials(path, &NetworkCredentials::default(), operation)
}

fn run_then_refresh_lfs_with_credentials(
    path: &str,
    credentials: &NetworkCredentials,
    operation: impl FnOnce() -> AppResult<()>,
) -> AppResult<()> {
    let before = repo_git_command(path).args(["rev-parse", "--verify", "HEAD"]).output().ok()
        .filter(|output| output.status.success());
    operation()?;
    if let Some(before) = before {
        super::lfs::refresh_between_trees_with_credentials(
            path, String::from_utf8_lossy(&before.stdout).trim(), "HEAD", credentials,
        )
            .map_err(|error| AppError::Git(format!("Git operation completed, but Git LFS could not update the worktree: {error}")))?;
    }
    Ok(())
}

/// Apply a local patch to the index and worktree, optionally committing it.
pub fn apply_local_patch(path: &str, file: &str, message: Option<&str>) -> AppResult<()> {
    apply_patch(path, file, message, None).map(|_| ())
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PatchApplication {
    Applied,
    Conflicted,
}

pub fn apply_cloud_patch(path: &str, file: &str, message: Option<&str>, base: &str) -> AppResult<PatchApplication> {
    apply_patch(path, file, message, Some(base))
}

fn apply_patch(path: &str, file: &str, message: Option<&str>, cloud_base: Option<&str>) -> AppResult<PatchApplication> {
    require_idle_worktree(path)?;
    if !std::path::Path::new(file).is_absolute() || !std::fs::metadata(file)?.is_file() {
        return Err(AppError::Git("Choose a local patch file".into()));
    }
    if let Some(message) = message {
        if message.trim().is_empty() {
            return Err(AppError::Git("Commit message is empty".into()));
        }
        let staged = repo_git_command(path)
            .args(["diff", "--cached", "--quiet", "--ignore-submodules=none", "--"])
            .output()?;
        match staged.status.code() {
            Some(0) => {}
            Some(1) => return Err(AppError::Git("Unstage existing changes before applying a patch as a commit".into())),
            _ => return Err(AppError::Git(String::from_utf8_lossy(&staged.stderr).trim().into())),
        }
    }
    let before = git_output(path, &["write-tree"])?;
    if let Err(direct_error) = run(path, &["apply", "--index", "--", file], false) {
        let Some(base) = cloud_base else { return Err(direct_error) };
        if let Ok(commit) = prepare_cloud_patch_commit(path, file, base, message) {
            let result = if message.is_some() {
                cherry_pick(path, &commit)
            } else {
                apply_without_commit(path, &commit, "cherry-pick")
            };
            return match result {
                Ok(()) => Ok(PatchApplication::Applied),
                Err(_) if git_output(path, &["ls-files", "--unmerged"]).is_ok_and(|files| !files.is_empty()) => {
                    Ok(PatchApplication::Conflicted)
                }
                Err(error) => Err(error),
            };
        }
        if let Err(merge_error) = run(path, &["apply", "--index", "--3way", "--", file], false) {
            let conflicts = git_output(path, &["ls-files", "--unmerged"])?;
            if conflicts.is_empty() {
                return Err(merge_error);
            }
            return Ok(PatchApplication::Conflicted);
        }
    }
    let refresh = (|| {
        let after = git_output(path, &["write-tree"])?;
        super::lfs::refresh_between_trees(path, &before, &after)
    })();
    refresh.map_err(|error| AppError::Git(format!(
        "The patch was applied, but Git LFS could not update the worktree: {error}",
    )))?;
    if let Some(message) = message {
        super::stage::commit(path, message, false).map_err(|error| AppError::Git(format!(
            "The patch was applied and remains staged after the commit failed: {error}",
        )))?;
    }
    Ok(PatchApplication::Applied)
}

fn prepare_cloud_patch_commit(path: &str, file: &str, base: &str, message: Option<&str>) -> AppResult<String> {
    if !matches!(base.len(), 40 | 64) || !base.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(AppError::Git("The Cloud Patch does not specify a complete base commit ID".into()));
    }
    let base = git_output(path, &["rev-parse", "--verify", &format!("{base}^{{commit}}")])?;
    let temp = tempfile::tempdir()?;
    let index = temp.path().join("index");
    let run_index = |args: &[&str]| -> AppResult<String> {
        let output = repo_git_command(path).env("GIT_INDEX_FILE", &index).args(args).output()?;
        if !output.status.success() {
            return Err(AppError::Git(String::from_utf8_lossy(&output.stderr).trim().into()));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().into())
    };
    run_index(&["read-tree", &base])?;
    run_index(&["apply", "--cached", "--", file])?;
    let tree = run_index(&["write-tree"])?;
    run_index(&["commit-tree", &tree, "-p", &base, "--no-gpg-sign", "-m", message.unwrap_or("Apply Cloud Patch")])
}

pub fn pull(path: &str, credentials: &NetworkCredentials) -> AppResult<()> {
    run_then_refresh_lfs_with_credentials(path, credentials, || {
        run_with_credentials(path, &["pull", "--no-edit"], true, credentials)
    })
}

pub fn push(path: &str, credentials: &NetworkCredentials) -> AppResult<()> {
    run_with_credentials(path, &["push"], true, credentials)
}

/// Merge `refname` into the current branch (no editor; conflicts surface as an error).
pub fn merge(path: &str, refname: &str) -> AppResult<()> {
    run_and_refresh_lfs(path, &["merge", "--no-edit", refname], false)
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RemoteMergeRelation {
    Contained,
    FastForward,
    Diverged,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct MergePreview {
    pub conflicts: bool,
    pub files: Vec<String>,
}

pub fn preview_remote_merge_automatically(path: &str, remote: &str, into: &str) -> AppResult<MergePreview> {
    require_builtin_merge_drivers(path)?;
    preview_remote_merge(path, remote, into)
}

pub(crate) fn cloud_conflict_snapshot(path: &str, target: &str, branch: &str) -> AppResult<(String, String, String, String)> {
    require_builtin_merge_drivers(path)?;
    let target_ref = format!("refs/remotes/{target}");
    let branch_ref = format!("refs/heads/{branch}");
    for reference in [&target_ref, &branch_ref] {
        run(path, &["check-ref-format", reference], false)?;
    }
    let base = git_output(path, &["rev-parse", "--verify", &format!("{target_ref}^{{commit}}")])?;
    let head = git_output(path, &["rev-parse", "--verify", &format!("{branch_ref}^{{commit}}")])?;
    let tree = git_output(path, &["merge-tree", "--write-tree", "--no-messages", "--", &base, &head])?;
    let root = git_output(path, &["rev-list", "--first-parent", "--max-parents=0", &head])?;
    Ok((root, base, head, tree))
}

fn require_builtin_merge_drivers(path: &str) -> AppResult<()> {
    let drivers = repo_git_command(path)
        .args(["config", "--includes", "--name-only", "--get-regexp", r"^merge\..*\.driver$"])
        .output()?;
    match drivers.status.code() {
        Some(0) => Err(AppError::Git("This repository configures external merge drivers. Run the conflict check manually to use them.".into())),
        Some(1) if drivers.stderr.is_empty() => Ok(()),
        _ => Err(AppError::Git(String::from_utf8_lossy(&drivers.stderr).trim().to_owned())),
    }
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamMergeConflict {
    pub remote: String,
    pub authors: Vec<String>,
    pub files: Vec<String>,
}

/// Check fetched branches with commits from the supplied team that neither
/// the integration branch nor the current branch contains.
pub fn preview_team_merge_conflicts(
    path: &str,
    target: &str,
    into: &str,
    team: &[String],
    branches: Option<&[String]>,
) -> AppResult<Vec<TeamMergeConflict>> {
    if team.is_empty() || branches.is_some_and(<[String]>::is_empty) {
        return Ok(Vec::new());
    }
    require_builtin_merge_drivers(path)?;
    let target_ref = format!("refs/remotes/{target}");
    let active_ref = format!("refs/heads/{into}");
    for reference in [&target_ref, &active_ref] {
        run(path, &["check-ref-format", reference], false)?;
    }
    let target_tip = git_output(path, &["rev-parse", "--verify", &format!("{target_ref}^{{commit}}")])?;
    let active_tip = git_output(path, &["rev-parse", "--verify", &format!("{active_ref}^{{commit}}")])?;
    let authors: std::collections::BTreeSet<_> = team.iter()
        .map(|email| email.trim().to_ascii_lowercase())
        .filter(|email| !email.is_empty())
        .collect();
    let branches = branches.map(|branches| branches.iter().map(String::as_str).collect::<std::collections::HashSet<_>>());
    let refs = git_output(path, &[
        "for-each-ref", "--format=%(refname:strip=2)%09%(objectname)%09%(symref)",
        &format!("--no-merged={target_tip}"), "refs/remotes/",
    ])?;
    let mut conflicts = Vec::new();
    for line in refs.lines() {
        let mut fields = line.splitn(3, '\t');
        let (Some(remote), Some(candidate)) = (fields.next(), fields.next()) else {
            continue;
        };
        if remote == target || fields.next().is_some_and(|alias| !alias.is_empty())
            || branches.as_ref().is_some_and(|branches| !branches.contains(remote))
        {
            continue;
        }
        let log = git_output(path, &[
            "log", "--format=%aE", candidate, "--not", &target_tip, &active_tip, "--",
        ])?;
        let matching: std::collections::BTreeSet<_> = log.lines()
            .map(|email| email.to_ascii_lowercase())
            .filter(|email| authors.contains(email))
            .collect();
        if matching.is_empty() {
            continue;
        }
        let base = repo_git_command(path)
            .args(["merge-base", &active_tip, candidate])
            .output()?;
        match base.status.code() {
            Some(0) => {}
            Some(1) if base.stderr.is_empty() => continue,
            _ => return Err(AppError::Git(String::from_utf8_lossy(&base.stderr).trim().to_owned())),
        }
        let preview = preview_merge_tips(path, &active_tip, candidate)?;
        if preview.conflicts {
            conflicts.push(TeamMergeConflict { remote: remote.to_owned(), authors: matching.into_iter().collect(), files: preview.files });
        }
    }
    Ok(conflicts)
}

pub fn preview_remote_merge(path: &str, remote: &str, into: &str) -> AppResult<MergePreview> {
    let source = format!("refs/remotes/{remote}");
    let target = format!("refs/heads/{into}");
    for name in [&source, &target] {
        run(path, &["check-ref-format", name], false)?;
    }

    preview_merge_tips(path, &target, &source)
}

fn preview_merge_tips(path: &str, target: &str, source: &str) -> AppResult<MergePreview> {
    // Merge the two committed trees without changing the branch, index, or worktree.
    let output = repo_git_command(path)
        .args(["merge-tree", "--write-tree", "--name-only", "-z", "--no-messages", "--", target, source])
        .output()?;
    match output.status.code() {
        Some(0) => Ok(MergePreview { conflicts: false, files: Vec::new() }),
        Some(1) => {
            let mut fields = output.stdout.split(|byte| *byte == 0);
            let tree = fields.next().unwrap_or_default();
            if !matches!(tree.len(), 40 | 64) || !tree.iter().all(u8::is_ascii_hexdigit) {
                return Err(AppError::Git("Git did not return a merge preview tree".into()));
            }
            let mut files = fields
                .take_while(|field| !field.is_empty())
                .map(|field| String::from_utf8_lossy(field).into_owned())
                .collect::<Vec<_>>();
            files.sort_unstable();
            files.dedup();
            Ok(MergePreview { conflicts: true, files })
        }
        _ => Err(AppError::Git(String::from_utf8_lossy(&output.stderr).trim().to_owned())),
    }
}

pub fn remote_merge_relation(path: &str, remote: &str, into: Option<&str>) -> AppResult<RemoteMergeRelation> {
    let base = into.map(|name| format!("refs/heads/{name}")).unwrap_or_else(|| "HEAD".into());
    let range = format!("{base}...refs/remotes/{remote}");
    let out = repo_git_command(path).args(["rev-list", "--left-right", "--count", &range, "--"]).output()?;
    if !out.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&out.stderr).trim().to_owned()));
    }
    let counts = String::from_utf8_lossy(&out.stdout);
    let mut counts = counts.split_whitespace();
    let left = counts.next().and_then(|value| value.parse::<u64>().ok());
    let right = counts.next().and_then(|value| value.parse::<u64>().ok());
    match (left, right) {
        (Some(_), Some(0)) => Ok(RemoteMergeRelation::Contained),
        (Some(0), Some(_)) => Ok(RemoteMergeRelation::FastForward),
        (Some(_), Some(_)) => Ok(RemoteMergeRelation::Diverged),
        _ => Err(AppError::Git("Could not compare the remote branch with the local branch".into())),
    }
}

pub fn merge_fast_forward(path: &str, refname: &str) -> AppResult<()> {
    run_and_refresh_lfs(path, &["merge", "--ff-only", "--", refname], false)
}

/// Apply commit `sha` onto the current branch. On conflict, leaves a cherry-pick
/// in progress (resolve, then continue/abort).
pub fn cherry_pick(path: &str, sha: &str) -> AppResult<()> {
    // network=true → GIT_EDITOR=true so the commit message editor never blocks.
    run_and_refresh_lfs(path, &["cherry-pick", sha], true)
}

/// Create a commit that reverses `sha`.
pub fn revert(path: &str, sha: &str) -> AppResult<()> {
    run_and_refresh_lfs(path, &["revert", "--no-edit", sha], true)
}

pub fn apply_without_commit(path: &str, revision: &str, kind: &str) -> AppResult<()> {
    require_idle_worktree(path)?;
    if run(path, &["diff", "--cached", "--quiet", "--"], false).is_err() {
        return Err(AppError::Git("Commit or unstage existing staged changes first so this operation can be aborted safely".into()));
    }
    let commit = git_output(path, &["rev-parse", "--verify", "--end-of-options", &format!("{revision}^{{commit}}")])?;
    let before = git_output(path, &["write-tree"])?;
    // The single-commit range makes Git save the sequencer options on conflict.
    run(path, &[sequencer_cmd(kind), "--no-commit", &format!("{commit}^!")], true)?;
    let after = git_output(path, &["write-tree"])?;
    super::lfs::refresh_between_trees(path, &before, &after)
}

/// Move HEAD (and optionally the index/worktree) to `target`.
/// `mode` is "soft" | "mixed" | "hard".
pub fn reset(path: &str, target: &str, mode: &str) -> AppResult<()> {
    let flag = match mode {
        "soft" => "--soft",
        "hard" => "--hard",
        _ => "--mixed",
    };
    run(path, &["reset", flag, target], false)
}

/// Subject of the most recent HEAD reflog entry (e.g. "commit: msg",
/// "checkout: moving from a to b"), or None when there's no reflog yet.
pub fn last_action(path: &str) -> Option<String> {
    let out = repo_git_command(path)
        .args(["reflog", "-1", "--format=%gs"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

const DETACHED_UNDO: &str = "gitmage: undo detached HEAD";
const DETACHED_REDO: &str = "gitmage: redo detached HEAD";

fn git_output(path: &str, args: &[&str]) -> AppResult<String> {
    let output = repo_git_command(path).args(args).output()?;
    if !output.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim_end().to_owned())
}

fn detached_head(path: &str) -> AppResult<bool> {
    let output = repo_git_command(path).args(["symbolic-ref", "--quiet", "HEAD"]).output()?;
    match output.status.code() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(AppError::Git("Could not determine whether HEAD is detached".into())),
    }
}

pub(super) fn require_idle_worktree(path: &str) -> AppResult<()> {
    for name in ["rebase-merge", "rebase-apply", "sequencer", "MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD"] {
        let marker = git_output(path, &["rev-parse", "--git-path", name])?;
        if std::path::Path::new(path).join(marker).exists() {
            return Err(AppError::Git("Finish the Git operation in progress first".into()));
        }
    }
    Ok(())
}

fn dirty_worktree(path: &str) -> AppResult<bool> {
    Ok(!git_output(path, &["status", "--porcelain", "--untracked-files=all", "--ignore-submodules=none"])?.is_empty())
}

fn move_detached_head(path: &str, target: &str, action: &str) -> AppResult<()> {
    require_idle_worktree(path)?;
    if dirty_worktree(path)? {
        return Err(AppError::Git("Undo and redo of detached HEAD changes require a clean working tree".into()));
    }
    let head = git_output(path, &["rev-parse", "--verify", "HEAD"])?;
    let target = git_output(path, &["rev-parse", "--verify", "--end-of-options", target])?;
    protect_ignored_files(path, &head, &target)?;
    let output = repo_git_command(path)
        .env("GIT_REFLOG_ACTION", action)
        .args(["reset", "--keep", &target])
        .output()?;
    if !output.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
    }
    Ok(())
}

const DROP_HEAD: &str = "gitmage: drop HEAD";
const UNDO_DROP: &str = "gitmage: undo HEAD drop";
const REDO_DROP: &str = "gitmage: redo HEAD drop";

#[derive(serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum HeadDropResult {
    Unavailable,
    NeedsStash { head: String, reference: String, target: String },
    Done { message: String },
}

fn protect_ignored_files(path: &str, head: &str, target: &str) -> AppResult<()> {
    let list = |options: &[&str]| -> AppResult<Vec<u8>> {
        let output = repo_git_command(path).args(options).output()?;
        if !output.status.success() {
            return Err(AppError::Git(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
        }
        Ok(output.stdout)
    };
    let ignored = list(&["ls-files", "-z", "--others", "--ignored", "--exclude-standard"])?;
    if ignored.is_empty() {
        return Ok(());
    }
    let incoming = list(&["diff", "--name-only", "--no-renames", "--diff-filter=AMT", "-z", head, target, "--"])?;
    let names = |bytes: Vec<u8>| bytes.split(|byte| *byte == 0).filter(|name| !name.is_empty()).map(<[u8]>::to_vec).collect::<std::collections::BTreeSet<_>>();
    let ignored = names(ignored);
    let incoming = names(incoming);
    let overlaps = |first: &std::collections::BTreeSet<Vec<u8>>, second: &std::collections::BTreeSet<Vec<u8>>| {
        first.iter().any(|name| {
            second.contains(name) || name.iter().enumerate().any(|(index, byte)| {
                *byte == b'/' && second.contains(&name[..index])
            })
        })
    };
    if overlaps(&ignored, &incoming) || overlaps(&incoming, &ignored) {
        return Err(AppError::Git("Moving HEAD would overwrite ignored files. Move those files out of the way first".into()));
    }
    Ok(())
}

pub fn head_drop(
    path: &str,
    action: &str,
    expected: Option<&str>,
    expected_ref: Option<&str>,
    expected_target: Option<&str>,
) -> AppResult<HeadDropResult> {
    let subject = last_action(path).unwrap_or_default();
    let (marker, message) = match action {
        "drop" if expected.is_some() => (DROP_HEAD, "Dropped the HEAD commit"),
        "undo" if [DROP_HEAD, REDO_DROP].iter().any(|marker| subject.starts_with(marker)) =>
            (UNDO_DROP, "Restored the dropped HEAD commit"),
        "redo" if subject.starts_with(UNDO_DROP) => (REDO_DROP, "Dropped the HEAD commit again"),
        "undo" | "redo" if expected_ref.is_none() => return Ok(HeadDropResult::Unavailable),
        _ => return Err(AppError::Git("The requested HEAD drop action is no longer available".into())),
    };
    require_idle_worktree(path)?;
    let head = git_output(path, &["rev-parse", "--verify", "HEAD"])?;
    let reference = git_output(path, &["rev-parse", "--symbolic-full-name", "HEAD"])?;
    if expected.is_some_and(|sha| sha != head) || expected_ref.is_some_and(|name| name != reference) {
        return Err(AppError::Git("HEAD changed. Review the current commit and try again".into()));
    }
    let target = if action == "drop" {
        let line = git_output(path, &["rev-list", "--parents", "--max-count=1", &head])?;
        let parents = line.split_whitespace().skip(1).collect::<Vec<_>>();
        let [parent] = parents.as_slice() else {
            return Err(AppError::Git("Only a HEAD commit with one parent can be dropped".into()));
        };
        parent.to_string()
    } else {
        git_output(path, &["rev-parse", "--verify", "HEAD@{1}"])?
    };
    if expected_ref.is_some() && expected_target != Some(target.as_str()) {
        return Err(AppError::Git("The target commit changed. Review the current commit and try again".into()));
    }
    protect_ignored_files(path, &head, &target)?;
    let dirty = dirty_worktree(path)?;
    if dirty {
        if expected_ref.is_none() {
            return Ok(HeadDropResult::NeedsStash { head, reference, target });
        }
        let ordinary = git_output(path, &["status", "--porcelain", "--untracked-files=all", "--ignore-submodules=dirty"])?;
        let all = git_output(path, &["status", "--porcelain", "--untracked-files=all", "--ignore-submodules=none"])?;
        if ordinary != all {
            return Err(AppError::Git("Stash or commit changes inside submodules first".into()));
        }
        super::stash::stash_save(path, Some("Before moving HEAD for a dropped commit"), true)?;
        if dirty_worktree(path)? {
            return Err(AppError::Git("Working changes remain after saving the stash".into()));
        }
        protect_ignored_files(path, &head, &target)?;

    }
    if git_output(path, &["rev-parse", "--verify", "HEAD"])? != head
        || git_output(path, &["rev-parse", "--symbolic-full-name", "HEAD"])? != reference
    {
        return Err(AppError::Git("HEAD changed. Review the current commit and try again".into()));
    }
    let output = repo_git_command(path)
        .env("GIT_REFLOG_ACTION", marker)
        .args(["-c", "core.logAllRefUpdates=true", "-c", "submodule.recurse=false", "reset", "--keep", &target])
        .output()?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        let suffix = if dirty { "\nYour changes are saved in the stash." } else { "" };
        return Err(AppError::Git(format!("{}{suffix}", error.trim())));
    }
    let message = if dirty { format!("{message}. Local changes are in the stash.") } else { message.into() };
    Ok(HeadDropResult::Done { message })
}

pub fn redo(path: &str) -> AppResult<String> {
    if !detached_head(path)? || !last_action(path).is_some_and(|subject| subject.starts_with(DETACHED_UNDO)) {
        return Err(AppError::Git("Nothing to redo".into()));
    }
    move_detached_head(path, "HEAD@{1}", DETACHED_REDO)?;
    Ok("Redid the detached HEAD change".into())
}

fn detached_undo_target(path: &str, subject: &str) -> AppResult<Option<String>> {
    if subject.starts_with("reset: moving to ") || subject.starts_with(DETACHED_REDO) {
        return Ok(Some("HEAD@{1}".into()));
    }
    if subject.starts_with("rebase (") && !subject.starts_with("rebase (abort)") {
        let entries = git_output(path, &["reflog", "--format=%H%x09%gs"])?;
        let mut entries = entries.lines().filter_map(|line| line.split_once('\t'));
        while let Some((_, entry)) = entries.next() {
            if entry.starts_with("rebase (start):") {
                return Ok(entries.next().map(|(sha, _)| sha.to_owned()));
            }
            if !entry.starts_with("rebase (") || entry.starts_with("rebase (abort)") {
                break;
            }
        }
    }
    Ok(None)
}

/// Undo the last *safely reversible* HEAD action:
///
/// - a commit → soft reset to HEAD@{1} (keeps the changes staged);
/// - a checkout → switch back to the previous branch.
///
/// Detached resets and rebases can be reversed when the worktree is clean.
/// Returns a short description.
pub fn undo(path: &str) -> AppResult<String> {
    if let Some(message) = super::rebase_stack::undo_finished_feature(path)? {
        return Ok(message);
    }
    let subject = last_action(path).ok_or_else(|| AppError::Git("nothing to undo".into()))?;
    if detached_head(path)? {
        if let Some(target) = detached_undo_target(path, &subject)? {
            move_detached_head(path, &target, DETACHED_UNDO)?;
            return Ok("Undid the detached HEAD change".into());
        }
    }
    if subject.starts_with("commit") {
        // covers "commit", "commit (amend)", "commit (initial)"
        run(path, &["reset", "--soft", "HEAD@{1}"], false)?;
        Ok("Undid the last commit — changes kept staged".into())
    } else if subject.starts_with("checkout:") {
        run(path, &["checkout", "-"], false)?;
        Ok("Switched back to the previous branch".into())
    } else {
        Err(AppError::Git(format!(
            "Can't safely auto-undo the last action ({subject}). Use the graph's reset/revert instead."
        )))
    }
}

/// All tags, newest first (by creation date).
pub fn tag_list(path: &str) -> AppResult<Vec<String>> {
    let out = repo_git_command(path)
        .args(["tag", "--sort=-creatordate"])
        .output()
        .map_err(|e| AppError::Git(format!("git: {e}")))?;
    if !out.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

/// Delete the remote branch, or only its tracking ref if the remote is gone.
pub fn branch_delete_remote(path: &str, remote: &str, branch: &str, local_only: bool) -> AppResult<()> {
    if !local_only && super::remote_list(path)?.iter().any(|entry| entry.name == remote) {
        let reference = format!("refs/heads/{branch}");
        run(path, &["push", "--delete", "--", remote, &reference], true)
    } else {
        run(path, &["branch", "-dr", "--", &format!("{remote}/{branch}")], false)
    }
}

fn sequencer_cmd(kind: &str) -> &'static str {
    if kind == "revert" {
        "revert"
    } else {
        "cherry-pick"
    }
}

pub(super) fn single_no_commit_sequence(directory: &std::path::Path) -> Option<&'static str> {
    let sequencer = directory.join("sequencer");
    let options = std::fs::read_to_string(sequencer.join("opts")).ok()?;
    if !options.lines().any(|line| line.trim() == "no-commit = true") {
        return None;
    }
    let todo = std::fs::read_to_string(sequencer.join("todo")).ok()?;
    let mut entries = todo.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#'));
    match (entries.next()?.split_whitespace().next()?, entries.next()) {
        ("pick", None) => Some("cherry-pick"),
        ("revert", None) => Some("revert"),
        _ => None,
    }
}

pub(super) fn stageable_sequencer_submodules(path: &str) -> AppResult<Vec<String>> {
    let entries = git_output(path, &["ls-files", "--unmerged", "-z"])?;
    let mut files = std::collections::BTreeSet::new();
    for entry in entries.split_terminator('\0') {
        let Some((info, file)) = entry.split_once('\t') else { return Ok(Vec::new()) };
        if !info.starts_with("160000 ") {
            return Ok(Vec::new());
        }
        files.insert(file);
    }
    for file in &files {
        let nested = std::path::Path::new(path).join(file);
        if !nested.join(".git").exists()
            || !repo_git_command(nested).args(["rev-parse", "--verify", "HEAD"]).output()?.status.success()
        {
            return Ok(Vec::new());
        }
    }
    Ok(files.into_iter().map(str::to_owned).collect())
}

pub fn stage_submodules_and_continue(path: &str, kind: &str, mut files: Vec<String>) -> AppResult<()> {
    files.sort_unstable();
    files.dedup();
    if super::status::git_dir(path).and_then(|directory| single_no_commit_sequence(&directory)) != Some(kind)
        || files.is_empty()
        || stageable_sequencer_submodules(path)? != files
    {
        return Err(AppError::Git("Stage and Continue requires all remaining conflicts to be initialized submodules in a no-commit operation".into()));
    }
    super::stage::run_with_pathspecs(path, &["--literal-pathspecs", "add"], files.iter().map(String::as_str))?;
    sequencer_continue(path, kind)
}

/// Continue an in-progress cherry-pick / revert after resolving conflicts.
pub fn sequencer_continue(path: &str, kind: &str) -> AppResult<()> {
    let operation = sequencer_cmd(kind);
    if super::status::git_dir(path).and_then(|directory| single_no_commit_sequence(&directory)) == Some(operation) {
        // Git's --continue would commit a resolved revert even with no-commit
        // saved in the options. Quit only after every conflict is staged.
        let after = git_output(path, &["write-tree"])?;
        let before = git_output(path, &["rev-parse", "HEAD^{tree}"])?;
        run(path, &[operation, "--quit"], false)?;
        return super::lfs::refresh_between_trees(path, &before, &after);
    }
    run_and_refresh_lfs(path, &[operation, "--continue"], true)
}

/// Abort an in-progress cherry-pick / revert.
pub fn sequencer_abort(path: &str, kind: &str) -> AppResult<()> {
    run(path, &[sequencer_cmd(kind), "--abort"], false)
}

/// Resolve a conflict by taking one side. A gitlink is an index entry,
/// so taking its side must not switch or stage the nested worktree's HEAD.
pub fn resolve_side(path: &str, file: &str, ours: bool) -> AppResult<()> {
    let output = repo_git_command(path)
        .args(["--literal-pathspecs", "ls-files", "--unmerged", "-z", "--", file])
        .output()?;
    if !output.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
    }
    let stage = if ours { "2" } else { "3" };
    let entries = String::from_utf8_lossy(&output.stdout);
    let gitlink = entries.split_terminator('\0').find_map(|entry| {
        let (fields, name) = entry.split_once('\t')?;
        let (oid, entry_stage) = fields.strip_prefix("160000 ")?.split_once(' ')?;
        (name == file && entry_stage == stage).then_some(oid)
    });
    if let Some(oid) = gitlink {
        let entry = format!("160000,{oid},{file}");
        return run(path, &["update-index", "--add", "--cacheinfo", &entry], false);
    }
    let side = if ours { "--ours" } else { "--theirs" };
    run(path, &["--literal-pathspecs", "checkout", side, "--", file], false)?;
    run(path, &["--literal-pathspecs", "add", "--", file], false)
}

fn tool_configured(path: &str, key: &str) -> bool {
    repo_git_command(path)
        .args(["config", "--get", key])
        .output()
        .map(|o| o.status.success() && !o.stdout.is_empty())
        .unwrap_or(false)
}

/// Launch the configured external diff tool for a file.
pub fn launch_difftool(path: &str, file: &str, staged: bool) -> AppResult<()> {
    if !tool_configured(path, "diff.tool") && !tool_configured(path, "merge.tool") {
        return Err(AppError::Msg(
            "No external diff tool configured (set git config diff.tool)".into(),
        ));
    }
    let mut args = vec!["--literal-pathspecs", "difftool", "--no-prompt"];
    if staged {
        args.push("--cached");
    }
    args.extend(["--", file]);
    run(path, &args, false)
}

/// Launch the configured external merge tool for a conflicted file.
pub fn launch_mergetool(path: &str, file: &str) -> AppResult<()> {
    if !tool_configured(path, "merge.tool") {
        return Err(AppError::Msg(
            "No external merge tool configured (set git config merge.tool)".into(),
        ));
    }
    if file.starts_with('-') || file.contains(['\n', '\r', '\t', '"', '\\']) {
        return Err(AppError::Git("This file name cannot be passed safely to git mergetool. Use the built-in conflict editor".into()));
    }
    // Git's mergetool script splits its file list on newlines without quoting
    // it. Disable shell glob expansion so a literal bracket or wildcard in
    // a conflicted path cannot select a different file.
    let alias = r#"alias.gitmage-mergetool=!f() { exec sh -f "$(git --exec-path)/git-mergetool" "$@"; }; f"#;
    run(path, &[
        "--literal-pathspecs", "-c", alias, "gitmage-mergetool", "--no-prompt", "--", file,
    ], false)
}

/// Raw contents of a (conflicted) working-tree file, including conflict markers.
pub fn conflict_content(path: &str, file: &str) -> AppResult<String> {
    let full = std::path::Path::new(path).join(file);
    std::fs::read_to_string(&full).map_err(|e| AppError::Git(format!("read {file}: {e}")))
}

/// Write a resolved file and mark it resolved (`git add`).
pub fn write_resolution(path: &str, file: &str, content: &str) -> AppResult<()> {
    let full = std::path::Path::new(path).join(file);
    std::fs::write(&full, content).map_err(|e| AppError::Git(format!("write {file}: {e}")))?;
    run(path, &["--literal-pathspecs", "add", "--", file], false)
}

/// Finish an in-progress merge using the prepared MERGE_MSG.
pub fn merge_continue(path: &str) -> AppResult<()> {
    let pending = super::gitflow::pending_flow_merge(path)?;
    let mut committed = false;
    let result = run_then_refresh_lfs(path, || {
        run(path, &["-c", "core.editor=true", "merge", "--continue"], false)?;
        committed = true;
        Ok(())
    });
    if !committed {
        return result;
    }
    super::gitflow::clear_flow_merge(path)?;
    if let Some(state) = pending {
        super::gitflow::complete_flow_merge(path, state)?;
    }
    result
}

pub fn merge_abort(path: &str) -> AppResult<()> {
    run(path, &["merge", "--abort"], false)?;
    super::gitflow::clear_flow_merge(path)
}

/// Rebase the current branch onto `onto` (conflicts surface as an error).
pub fn rebase(path: &str, onto: &str) -> AppResult<()> {
    // network=true sets GIT_EDITOR=true so a replay never blocks on an editor.
    run_and_refresh_lfs(path, &["rebase", onto], true)
}

pub fn rebase_continue(path: &str) -> AppResult<()> {
    run_and_refresh_lfs(path, &["rebase", "--continue"], true)
}

pub fn rebase_abort(path: &str) -> AppResult<()> {
    run(path, &["rebase", "--abort"], false)
}

/// Commits in `base..HEAD` (non-merge), oldest first — the interactive-rebase range.
pub fn rebase_todo_commits(path: &str, base: &str) -> AppResult<Vec<RebaseCommit>> {
    let out = repo_git_command(path)
        .args([
            "log",
            "--reverse",
            "--no-merges",
            &format!("--format=%H{US}%s"),
            &format!("{base}..HEAD"),
        ])
        .output()
        .map_err(|e| AppError::Git(format!("git log: {e}")))?;
    if !out.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let (sha, subject) = l.split_once(US)?;
            Some(RebaseCommit {
                sha: sha.to_string(),
                subject: subject.to_string(),
            })
        })
        .collect())
}

/// Run an interactive rebase onto `base` with a pre-built `todo` sheet.
/// The sequence editor just overwrites git's todo file with our content, and
/// GIT_EDITOR is a no-op so squash/fixup don't block on a message editor.
pub fn rebase_interactive(path: &str, base: &str, todo: &str) -> AppResult<()> {
    let tmp = std::env::temp_dir().join(format!("gitmage-rebase-todo-{base}"));
    std::fs::write(&tmp, todo).map_err(|e| AppError::Git(format!("write todo: {e}")))?;

    let seq_editor = format!("cp '{}'", tmp.display());
    let out = repo_git_command(path)
        .args(["rebase", "-i", base])
        .env("GIT_SEQUENCE_EDITOR", seq_editor)
        .env("GIT_EDITOR", "true")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output();
    let _ = std::fs::remove_file(&tmp);

    let out = out.map_err(|e| AppError::Git(format!("git rebase -i: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let outp = String::from_utf8_lossy(&out.stdout);
        return Err(AppError::Git(
            format!("{}\n{}", err.trim(), outp.trim()).trim().to_string(),
        ));
    }
    Ok(())
}

// Helpers below are defined after this module for historical reasons; the test
// module intentionally sits mid-file.
#[allow(clippy::items_after_test_module)]
#[cfg(test)]
mod tests {
    #[test]
    fn creates_a_branch_at_an_explicit_tag_without_switching_branches() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().to_str().unwrap();
        let git = |args: &[&str]| super::git_output(path, args).unwrap();
        git(&["init", "-b", "main"]);
        let commit = |message: &str| {
            git(&[
                "-c", "user.name=Tester", "-c", "user.email=test@example.test",
                "-c", "commit.gpgsign=false", "commit", "--allow-empty", "-m", message,
            ]);
        };
        commit("Tag target");
        git(&["tag", "release"]);
        commit("Newer commit");
        git(&["branch", "release"]);

        super::create_branch_at(path, "OPS-32", "refs/tags/release", false).unwrap();
        assert_eq!(
            git(&["rev-parse", "OPS-32"]),
            git(&["rev-parse", "refs/tags/release"])
        );
        assert_eq!(git(&["branch", "--show-current"]).trim(), "main");
    }

    #[test]
    fn team_conflicts_use_exact_remote_refs_and_unmerged_team_authors() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().to_str().unwrap();
        let git = |args: &[&str]| super::git_output(path, args).unwrap();
        let file = fixture.path().join("shared.txt");
        git(&["init", "-b", "main"]);
        git(&["config", "user.name", "Patch Tester"]);
        git(&["config", "user.email", "me@example.test"]);
        git(&["config", "commit.gpgsign", "false"]);
        std::fs::write(&file, "base\n").unwrap();
        git(&["add", "shared.txt"]);
        git(&["commit", "-m", "Base"]);
        git(&["update-ref", "refs/remotes/team/origin/main", "HEAD"]);
        git(&["checkout", "-b", "coworker", "main"]);
        std::fs::write(&file, "team change\n").unwrap();
        git(&["commit", "-am", "Team change", "--author", "Teammate <peer@example.test>"]);
        git(&["update-ref", "refs/remotes/team/origin/coworker", "HEAD"]);
        git(&["symbolic-ref", "refs/remotes/team/origin/HEAD", "refs/remotes/team/origin/coworker"]);
        git(&["checkout", "-b", "other", "main"]);
        std::fs::write(&file, "external change\n").unwrap();
        git(&["commit", "-am", "External change", "--author", "External <external@example.test>"]);
        git(&["update-ref", "refs/remotes/team/coworker", "HEAD"]);
        git(&["checkout", "-b", "feature", "main"]);
        std::fs::write(&file, "current change\n").unwrap();
        git(&["commit", "-am", "Current change"]);
        let tree = git(&["rev-parse", "HEAD^{tree}"]);
        let unrelated = git(&["-c", "user.email=peer@example.test", "commit-tree", &tree, "-m", "Unrelated root"]);
        git(&["update-ref", "refs/remotes/team/origin/alternate-root", &unrelated]);
        let status_before = git(&["status", "--porcelain"]);

        let team = vec!["PEER@example.test".to_owned()];
        let branches = vec![
            "team/origin/alternate-root".into(), "team/origin/coworker".into(), "team/coworker".into(),
        ];
        let conflicts = super::preview_team_merge_conflicts(path, "team/origin/main", "feature", &team, Some(&branches)).unwrap();
        assert_eq!(conflicts, vec![super::TeamMergeConflict {
            remote: "team/origin/coworker".into(),
            authors: vec!["peer@example.test".into()],
            files: vec!["shared.txt".into()],
        }]);
        git(&["update-ref", "refs/remotes/team/origin/main", "refs/heads/coworker"]);
        let resolved = super::preview_team_merge_conflicts(
            path, "team/origin/main", "feature", &team, Some(&branches),
        ).unwrap();
        assert!(resolved.is_empty());
        assert_eq!(git(&["status", "--porcelain"]), status_before);
        assert_eq!(std::fs::read_to_string(file).unwrap(), "current change\n");
    }

    #[test]
    fn cloud_patch_leaves_conflicts_available_for_manual_resolution() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().to_str().unwrap();
        let git = |args: &[&str]| super::git_output(path, args).unwrap();
        git(&["init", "-b", "main"]);
        git(&["config", "user.name", "Patch Tester"]);
        git(&["config", "user.email", "patch@example.test"]);
        git(&["config", "commit.gpgsign", "false"]);
        let content = fixture.path().join("message.txt");
        std::fs::write(&content, "base\n").unwrap();
        git(&["add", "message.txt"]);
        git(&["commit", "-m", "Base"]);
        git(&["checkout", "-b", "source"]);
        std::fs::write(&content, "patch version\n").unwrap();
        git(&["commit", "-am", "Patch"]);
        let patch = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(patch.path(), super::super::range_patch(path, &[git(&["rev-parse", "HEAD"])], false).unwrap()).unwrap();
        git(&["checkout", "main"]);
        std::fs::write(&content, "local version\n").unwrap();
        git(&["commit", "-am", "Local"]);
        let head = git(&["rev-parse", "HEAD"]);
        let patch_path = patch.path().to_str().unwrap();

        assert!(super::apply_local_patch(path, patch_path, None).is_err());
        assert!(git(&["ls-files", "--unmerged"]).is_empty());

        assert_eq!(super::apply_cloud_patch(path, patch_path, Some("Apply cloud patch"), "").unwrap(), super::PatchApplication::Conflicted);
        assert_eq!(git(&["rev-parse", "HEAD"]), head);
        assert!(git(&["ls-files", "--unmerged"]).contains("message.txt"));
        let conflicted = std::fs::read_to_string(&content).unwrap();
        assert!(conflicted.contains("patch version") && conflicted.contains("local version"));

        std::fs::write(&content, "resolved version\n").unwrap();
        git(&["add", "message.txt"]);
        git(&["commit", "-m", "Apply resolved Cloud Patch"]);
        assert_eq!(git(&["show", "HEAD:message.txt"]), "resolved version");
    }

    #[test]
    fn applies_a_gitlink_patch_without_moving_the_checked_out_submodule() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().to_str().unwrap();
        let git = |args: &[&str]| super::git_output(path, args).unwrap();
        git(&["init", "-b", "main"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["commit", "--allow-empty", "-m", "Root"]);
        let original = git(&["rev-parse", "HEAD"]);
        git(&["commit", "--allow-empty", "-m", "Next"]);
        let next = git(&["rev-parse", "HEAD"]);
        git(&["clone", "--no-hardlinks", ".", "vendor"]);
        let vendor = fixture.path().join("vendor");
        let child = |args: &[&str]| super::git_output(vendor.to_str().unwrap(), args).unwrap();
        child(&["checkout", "--detach", &original]);
        git(&["update-index", "--add", "--cacheinfo", &format!("160000,{original},vendor")]);
        git(&["config", "-f", ".gitmodules", "submodule.vendor.path", "vendor"]);
        git(&["config", "-f", ".gitmodules", "submodule.vendor.url", "./vendor"]);
        git(&["add", ".gitmodules"]);
        git(&["commit", "-m", "Track vendor"]);
        child(&["-c", "user.name=Test", "-c", "user.email=test@example.com",
            "commit", "--allow-empty", "-m", "Local submodule work"]);
        let local = child(&["rev-parse", "HEAD"]);
        let head = git(&["rev-parse", "HEAD"]);
        let file = fixture.path().join("vendor.patch");
        std::fs::write(&file, format!(
            "diff --git a/vendor b/vendor\nindex {original}..{next} 160000\n--- a/vendor\n+++ b/vendor\n@@ -1 +1 @@\n-Subproject commit {original}\n+Subproject commit {next}\n",
        )).unwrap();

        let file = file.to_str().unwrap();
        super::apply_local_patch(path, file, None).unwrap();
        assert_eq!(git(&["rev-parse", ":vendor"]), next);
        assert_eq!(child(&["rev-parse", "HEAD"]), local);
        assert_eq!(git(&["rev-parse", "HEAD"]), head);

        git(&["reset", "HEAD", "--", "vendor"]);
        std::fs::write(fixture.path().join("unrelated"), "Other work").unwrap();
        git(&["add", "--", "unrelated"]);
        let error = super::apply_local_patch(path, file, Some("Apply vendor update")).unwrap_err();
        assert!(error.to_string().contains("Unstage existing changes"));
        assert_eq!(git(&["rev-parse", ":vendor"]), original);
        assert_eq!(git(&["diff", "--cached", "--name-only"]), "unrelated");

        git(&["reset", "HEAD", "--", "unrelated"]);
        super::apply_local_patch(path, file, Some("Apply vendor update")).unwrap();
        assert_eq!(git(&["rev-parse", "HEAD:vendor"]), next);
        assert_eq!(git(&["rev-parse", "HEAD^"]), head);
        assert_eq!(git(&["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD"]), "vendor");
        assert_eq!(child(&["rev-parse", "HEAD"]), local);

        git(&["update-index", "--add", "--cacheinfo", &format!("160000,{local},vendor")]);
        git(&["commit", "-m", "Record divergent vendor commit"]);
        let divergent = git(&["rev-parse", "HEAD"]);
        assert_eq!(super::apply_cloud_patch(path, file, Some("Apply vendor update"), &head).unwrap(), super::PatchApplication::Conflicted);
        assert_eq!(git(&["rev-parse", "HEAD"]), divergent);
        assert_eq!(git(&["rev-parse", ":2:vendor"]), local);
        assert_eq!(git(&["rev-parse", ":3:vendor"]), next);
        let status = super::super::status::status(path).unwrap();
        assert_eq!(status.sequencer, "cherry-pick");
        assert!(status.sequencer_stageable_submodules.is_empty());
        assert!(super::stage_submodules_and_continue(path, "cherry-pick", vec!["vendor".into()]).is_err());

        super::resolve_side(path, "vendor", false).unwrap();
        assert_eq!(git(&["rev-parse", ":vendor"]), next);
        assert_eq!(child(&["rev-parse", "HEAD"]), local);
        super::sequencer_continue(path, "cherry-pick").unwrap();
        assert_eq!(git(&["rev-parse", "HEAD:vendor"]), next);
        assert_eq!(git(&["log", "-1", "--format=%s"]), "Apply vendor update");
        assert_eq!(child(&["rev-parse", "HEAD"]), local);

        git(&["reset", "--mixed", &divergent]);
        assert_eq!(super::apply_cloud_patch(path, file, None, &head).unwrap(), super::PatchApplication::Conflicted);
        super::resolve_side(path, "vendor", false).unwrap();
        super::sequencer_continue(path, "cherry-pick").unwrap();
        assert_eq!(git(&["rev-parse", "HEAD"]), divergent);
        assert_eq!(git(&["rev-parse", ":vendor"]), next);
        assert_eq!(child(&["rev-parse", "HEAD"]), local);

        git(&["reset", "--mixed", &divergent]);
        git(&["config", "submodule.recurse", "true"]);
        child(&["-c", "user.name=Test", "-c", "user.email=test@example.com",
            "commit", "--allow-empty", "-m", "Unstaged nested commit"]);
        let unstaged = child(&["rev-parse", "HEAD"]);
        assert_eq!(super::apply_cloud_patch(path, file, Some("Cancel vendor update"), &head).unwrap(), super::PatchApplication::Conflicted);
        assert_eq!(child(&["rev-parse", "HEAD"]), unstaged);
        super::sequencer_abort(path, "cherry-pick").unwrap();
        assert_eq!(git(&["rev-parse", "HEAD"]), divergent);
        assert_eq!(git(&["rev-parse", ":vendor"]), local);
        assert_eq!(child(&["rev-parse", "HEAD"]), unstaged);
        assert_eq!(super::apply_cloud_patch(path, file, None, &head).unwrap(), super::PatchApplication::Conflicted);
        let status = super::super::status::status(path).unwrap();
        assert_eq!(status.sequencer, "cherry-pick");
        assert_eq!(status.sequencer_stageable_submodules, ["vendor"]);
        super::stage_submodules_and_continue(path, "cherry-pick", vec!["vendor".into()]).unwrap();
        assert_eq!(git(&["rev-parse", "HEAD"]), divergent);
        assert_eq!(git(&["rev-parse", ":vendor"]), unstaged);
        assert_eq!(child(&["rev-parse", "HEAD"]), unstaged);
        assert!(super::super::status::status(path).unwrap().sequencer.is_empty());
    }

    #[test]
    fn fetches_one_configured_remote_even_when_another_is_unavailable() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().to_str().unwrap();
        let git = |args: &[&str]| super::git_output(path, args).unwrap();
        git(&["init", "-b", "main"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["commit", "--allow-empty", "-m", "Fork tip"]);
        let tip = git(&["rev-parse", "HEAD"]);
        git(&["init", "--bare", "fork.git"]);
        git(&["push", "./fork.git", "main"]);
        git(&["remote", "add", "fork", "./fork.git"]);
        git(&["remote", "add", "unavailable", "./missing.git"]);

        let credentials = super::NetworkCredentials::default();
        super::fetch(path, Some("fork"), &credentials).unwrap();
        assert_eq!(git(&["rev-parse", "refs/remotes/fork/main"]), tip);
        assert!(super::fetch(path, Some("./fork.git"), &credentials).is_err());
        assert!(super::fetch(path, None, &credentials).is_err());
    }

    #[test]
    fn pull_diff_fallback_fetches_a_fork_head_and_uses_the_merge_base() {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("source");
        let bare = fixture.path().join("target.git");
        let review = fixture.path().join("review");
        for directory in [&source, &bare, &review] {
            std::fs::create_dir(directory).unwrap();
        }
        let source_path = source.to_str().unwrap();
        let bare_path = bare.to_str().unwrap();
        let review_path = review.to_str().unwrap();
        let git = |args: &[&str]| super::git_output(source_path, args).unwrap();
        git(&["init", "-b", "main"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["commit", "--allow-empty", "-m", "root"]);
        git(&["checkout", "-b", "fork"]);
        std::fs::write(source.join("feature.txt"), "fork change\n").unwrap();
        git(&["add", "feature.txt"]);
        git(&["commit", "-m", "feature"]);
        let head = git(&["rev-parse", "HEAD"]);
        git(&["checkout", "main"]);
        std::fs::write(source.join("base.txt"), "base only\n").unwrap();
        git(&["add", "base.txt"]);
        git(&["commit", "-m", "advance base"]);
        let base = git(&["rev-parse", "HEAD"]);
        super::git_output(bare_path, &["init", "--bare"]).unwrap();
        git(&["push", bare_path, "main", "fork:refs/pull/42/head"]);
        super::git_output(review_path, &["init", "-b", "main"]).unwrap();
        super::git_output(review_path, &["remote", "add", "origin", bare_path]).unwrap();

        let diff = super::diff_pull_commits(review_path, "origin", 42, &base, &head, &Default::default()).unwrap();
        assert!(diff.contains("+fork change\n"));
        assert!(!diff.contains("base.txt"));
        assert_eq!(super::git_output(review_path, &["status", "--porcelain"]).unwrap(), "");
        assert_eq!(super::git_output(review_path, &["remote"]).unwrap(), "origin");
    }

    #[test]
    fn stored_credentials_are_restricted_to_their_https_hosts() {
        use std::{io::Write, process::Stdio};

        let directory = tempfile::tempdir().unwrap();
        for (scheme, host, allowed) in [
            ("https", "gitlab.com", true),
            ("https", "gitlab.com:443", true),
            ("https", "gitlab.com:8443", false),
            ("http", "gitlab.com", false),
            ("https", "other.example", false),
            ("https", "github.com", true),
            ("http", "github.com", false),
            ("https", "bitbucket.org", true),
            ("https", "bitbucket.org:443", true),
            ("https", "bitbucket.org:8443", false),
            ("http", "bitbucket.org", false),
            ("https", "bitbucket.org.example", false),
            ("https", "git.example.test:8443", true),
            ("https", "git.example.test", false),
            ("https", "git.example.test:443", false),
            ("http", "git.example.test:8443", false),
            ("https", "git.example.test.other:8443", false),
        ] {
            let mut command = super::git_command();
            command.current_dir(directory.path())
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", directory.path().join("no-config"))
                .env("GIT_ASKPASS", "")
                .env("GIT_TERMINAL_PROMPT", "0");
            super::configure_https_credential(&mut command, "gitlab.com", "oauth2", "GITMAGE_GITLAB_TOKEN", "synthetic-token");
            super::configure_https_credential(&mut command, "github.com", "x-access-token", "GITMAGE_GITHUB_TOKEN", "github-token");
            super::configure_bitbucket_credential(&mut command, "bitbucket-token");
            super::configure_https_credential(&mut command, "git.example.test:8443", "x-access-token", "GITMAGE_FORGE_PAT", "enterprise-token");
            let mut child = command.args(["credential", "fill"])
                .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
                .spawn().unwrap();
            write!(child.stdin.take().unwrap(), "protocol={scheme}\nhost={host}\n\n").unwrap();
            let output = child.wait_with_output().unwrap();
            assert_eq!(output.status.success(), allowed);
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert_eq!(stdout.contains("password=synthetic-token"), allowed && host.starts_with("gitlab.com"));
            assert_eq!(stdout.contains("password=github-token"), allowed && host == "github.com");
            let bitbucket = allowed && host.starts_with("bitbucket.org");
            assert_eq!(stdout.contains("password=bitbucket-token"), bitbucket);
            assert_eq!(stdout.contains("username=x-bitbucket-api-token-auth"), bitbucket);
            assert_eq!(stdout.contains("password=enterprise-token"), allowed && host == "git.example.test:8443");
        }
    }

    #[test]
    fn azure_authorization_header_is_scoped_to_the_selected_repository() {
        let directory = tempfile::tempdir().unwrap();
        let credential = AzureGitCredential {
            url: reqwest::Url::parse("https://dev.azure.com/team/Project%20One/_git/Repo").unwrap(),
            token: "synthetic-token".into(),
        };
        for (url, expected) in [
            ("https://dev.azure.com/team/Project%20One/_git/Repo/info/refs", true),
            ("https://dev.azure.com/team/Project%20One/_git/RepoElse/info/refs", false),
            ("https://dev.azure.com/other/Project%20One/_git/Repo/info/refs", false),
            ("https://dev.azure.com.example/team/Project%20One/_git/Repo/info/refs", false),
            ("http://dev.azure.com/team/Project%20One/_git/Repo/info/refs", false),
        ] {
            let mut command = super::git_command();
            command.current_dir(directory.path())
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", directory.path().join("no-config"));
            super::configure_azure_credential(&mut command, &credential);
            assert!(command.get_args().all(|arg| !arg.to_string_lossy().contains("synthetic-token")));
            let output = command.args(["config", "--get-urlmatch", "http.extraHeader", url]).output().unwrap();
            assert_eq!(output.status.success(), expected);
            assert_eq!(String::from_utf8_lossy(&output.stdout).contains("Authorization: Bearer synthetic-token"), expected);
        }
    }

    #[test]
    fn clone_persists_bitbucket_auth_choice_without_persisting_the_token() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        let target = directory.path().join("target");
        super::init(source.to_str().unwrap()).unwrap();

        let credential = super::CloneCredential::Bitbucket("synthetic-secret".into());
        super::clone(source.to_str().unwrap(), target.to_str().unwrap(), Some(&credential)).unwrap();
        let config = std::fs::read_to_string(target.join(".git/config")).unwrap();
        let marker = super::git_output(
            target.to_str().unwrap(),
            &["config", "--local", "--bool", "--get", crate::forge::bitbucket::PERSONAL_GIT_AUTH_CONFIG],
        ).unwrap();
        assert_eq!(marker, "true");
        assert!(!config.contains("synthetic-secret"));
        assert!(crate::forge::bitbucket::git_token(target.to_str().unwrap()).unwrap().is_none());
    }
    use super::*;
    use std::path::Path;

    fn g(dir: &Path, args: &[&str]) {
        let ok = repo_git_command(dir)
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?} failed");
    }

    #[test]
    fn resolves_gitlink_to_the_selected_side_without_moving_the_nested_head() {
        use std::{io::Write, process::Stdio};

        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().to_str().unwrap();
        let nested = temp.path().join("vendor [shared]");
        std::fs::create_dir(&nested).unwrap();
        let nested_path = nested.to_str().unwrap();
        let git = |args: &[&str]| git_output(path, args).unwrap();
        let child_git = |args: &[&str]| git_output(nested_path, args).unwrap();
        git(&["init", "-b", "main"]);
        child_git(&["init", "-b", "main"]);
        child_git(&["config", "user.name", "Test User"]);
        child_git(&["config", "user.email", "test@example.com"]);
        child_git(&["commit", "--allow-empty", "-m", "Base"]);
        let base = child_git(&["rev-parse", "HEAD"]);
        child_git(&["commit", "--allow-empty", "-m", "Ours"]);
        let ours = child_git(&["rev-parse", "HEAD"]);
        child_git(&["commit", "--allow-empty", "-m", "Theirs"]);
        let theirs = child_git(&["rev-parse", "HEAD"]);
        child_git(&["switch", "--detach"]);
        child_git(&["commit", "--allow-empty", "-m", "Unstaged detached commit"]);
        let checked_out = child_git(&["rev-parse", "HEAD"]);
        let file = "vendor [shared]";
        let zero = "0".repeat(base.len());

        for (take_ours, expected) in [(true, &ours), (false, &theirs)] {
            let mut index_info = repo_git_command(path).args(["update-index", "--index-info"])
                .stdin(Stdio::piped()).spawn().unwrap();
            let input = format!("0 {zero}\t{file}\n160000 {base} 1\t{file}\n160000 {ours} 2\t{file}\n160000 {theirs} 3\t{file}\n");
            index_info.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
            assert!(index_info.wait().unwrap().success());

            resolve_side(path, file, take_ours).unwrap();

            assert_eq!(git(&["ls-files", "--stage"]), format!("160000 {expected} 0\t{file}"));
            assert_eq!(child_git(&["rev-parse", "HEAD"]), checked_out);
        }
    }

    #[test]
    fn completes_merge_cherry_pick_and_revert_after_resolving_a_gitlink_conflict() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let path = root.to_str().unwrap();
        let module = "vendor";
        let nested = root.join(module);
        std::fs::create_dir(&nested).unwrap();
        let nested_path = nested.to_str().unwrap();
        let git = |args: &[&str]| git_output(path, args).unwrap();
        let child = |args: &[&str]| git_output(nested_path, args).unwrap();
        for repository in [path, nested_path] {
            git_output(repository, &["init", "-b", "main"]).unwrap();
            git_output(repository, &["config", "user.name", "Test User"]).unwrap();
            git_output(repository, &["config", "user.email", "test@example.com"]).unwrap();
        }

        child(&["commit", "--allow-empty", "-m", "Nested base"]);
        let base = child(&["rev-parse", "HEAD"]);
        child(&["commit", "--allow-empty", "-m", "Nested side"]);
        let side = child(&["rev-parse", "HEAD"]);
        child(&["switch", "--detach", &base]);
        child(&["commit", "--allow-empty", "-m", "Nested main"]);
        let main = child(&["rev-parse", "HEAD"]);
        child(&["commit", "--allow-empty", "-m", "Unstaged detached commit"]);
        let checked_out = child(&["rev-parse", "HEAD"]);

        let stage_link = |sha| git(&["update-index", "--add", "--cacheinfo", &format!("160000,{sha},{module}")]);
        git(&["config", "-f", ".gitmodules", "submodule.vendor.path", module]);
        git(&["config", "-f", ".gitmodules", "submodule.vendor.url", "./vendor"]);
        git(&["add", "--", ".gitmodules"]);
        stage_link(&base);
        git(&["commit", "-m", "Superproject base"]);
        git(&["switch", "-c", "side"]);
        stage_link(&side);
        std::fs::write(root.join("side"), "side change\n").unwrap();
        git(&["add", "--", "side"]);
        git(&["commit", "-m", "Superproject side"]);
        let side_commit = git(&["rev-parse", "HEAD"]);

        git(&["switch", "main"]);
        stage_link(&main);
        git(&["commit", "-m", "Superproject main"]);
        let main_commit = git(&["rev-parse", "HEAD"]);

        stage_link(&side);
        assert!(merge_continue(path).is_err());
        assert_eq!(git(&["rev-parse", "HEAD"]), main_commit);
        assert_eq!(git(&["rev-parse", ":vendor"]), side);
        stage_link(&main);

        let finish = |operation, result: AppResult<()>, expected: &str| {
            assert!(result.is_err(), "{operation} should stop on a gitlink conflict");
            assert!(git(&["ls-files", "--unmerged"]).contains("160000"));
            assert!(super::super::status::status(path).unwrap().sequencer_stageable_submodules.is_empty());
            assert!(stage_submodules_and_continue(path, operation, vec![module.into()]).is_err());
            resolve_side(path, module, false).unwrap();
            assert!(git(&["ls-files", "--unmerged"]).is_empty());
            if operation == "merge" {
                merge_continue(path).unwrap();
            } else {
                sequencer_continue(path, operation).unwrap();
            }
            assert_eq!(git(&["rev-parse", "HEAD:vendor"]), expected);
            assert_eq!(child(&["rev-parse", "HEAD"]), checked_out);
            require_idle_worktree(path).unwrap();
        };

        finish("merge", merge(path, "side"), &side);
        git(&["switch", "-c", "pick-test", &main_commit]);
        finish("cherry-pick", cherry_pick(path, &side_commit), &side);

        git(&["switch", "-c", "revert-test", &side_commit]);
        stage_link(&main);
        git(&["commit", "-m", "Advance nested commit"]);
        let revert_start = git(&["rev-parse", "HEAD"]);
        finish("revert", revert(path, &side_commit), &base);

        for (operation, start, expected) in [
            ("cherry-pick", &main_commit, &side),
            ("revert", &revert_start, &base),
        ] {
            git(&["switch", "--detach", start]);
            assert!(apply_without_commit(path, &side_commit, operation).is_err());
            let status = super::super::status::status(path).unwrap();
            assert_eq!(status.sequencer, operation);
            assert_eq!(status.sequencer_stageable_submodules, [module]);
            assert!(sequencer_continue(path, operation).is_err(), "unresolved gitlink");
            let expected = if operation == "cherry-pick" {
                use std::io::Write;
                use std::process::Stdio;

                let second = "vendor [second]";
                git(&["clone", "--no-hardlinks", nested_path, second]);
                let mut index_info = repo_git_command(path).args(["update-index", "--index-info"])
                    .stdin(Stdio::piped()).spawn().unwrap();
                let input = format!("160000 {base} 1\t{second}\n160000 {main} 2\t{second}\n160000 {side} 3\t{second}\n");
                index_info.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
                assert!(index_info.wait().unwrap().success());

                let untouched = git(&["ls-files", "--unmerged"]);
                assert!(stage_submodules_and_continue(path, operation, vec![module.into()]).is_err());
                assert_eq!(git(&["ls-files", "--unmerged"]), untouched);
                let status = super::super::status::status(path).unwrap();
                assert_eq!(status.sequencer_stageable_submodules, [module, second]);
                stage_submodules_and_continue(path, operation, vec![second.into(), module.into()]).unwrap();
                assert_eq!(git(&["rev-parse", &format!(":{second}")]), checked_out);
                &checked_out
            } else {
                resolve_side(path, module, false).unwrap();
                sequencer_continue(path, operation).unwrap();
                expected
            };
            assert_eq!(git(&["rev-parse", "HEAD"]), *start);
            assert_eq!(git(&["rev-parse", ":vendor"]), *expected);
            assert_eq!(child(&["rev-parse", "HEAD"]), checked_out);
            require_idle_worktree(path).unwrap();
            git(&["reset", "--hard", start]);
        }
    }

    #[test]
    fn checks_out_and_pushes_to_the_selected_slash_remote() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().to_str().unwrap();
        let git = |args: &[&str]| git_output(path, args).unwrap();
        git(&["init", "-b", "main"]);
        git(&["config", "user.name", "Test User"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["commit", "--allow-empty", "-m", "Base"]);
        let base = git(&["rev-parse", "HEAD"]);
        git(&["init", "--bare", "first.git"]);
        git(&["init", "--bare", "second.git"]);
        git(&["remote", "add", "team", "./first.git"]);
        // Newer Git rejects adding overlapping remotes through porcelain. Existing config can still contain both.
        git(&["config", "remote.team/origin.url", "./second.git"]);
        git(&["config", "remote.team/origin.fetch", "+refs/heads/*:refs/remotes/team/origin/*"]);
        git(&["update-ref", "refs/remotes/team/topic", &base]);
        git(&["commit", "--allow-empty", "-m", "Selected tip"]);
        let tip = git(&["rev-parse", "HEAD"]);
        git(&["update-ref", "refs/remotes/team/origin/topic", &tip]);

        checkout_tracking_branch(path, "topic", "team/origin/topic", None, false).unwrap();
        assert_eq!(git(&["rev-parse", "HEAD"]), tip);
        assert_eq!(git(&["config", "branch.topic.remote"]), "team/origin");
        push(path, &NetworkCredentials::default()).unwrap();
        assert_eq!(git(&["--git-dir=second.git", "rev-parse", "refs/heads/topic"]), tip);
        assert!(git_output(path, &["--git-dir=first.git", "rev-parse", "--verify", "refs/heads/topic"]).is_err());
        assert!(checkout_tracking_branch(path, "topic", "team/topic", None, false).is_err());
        git(&["switch", "main"]);
        checkout_tracking_branch(path, "topic", "team/origin/topic", None, false).unwrap();
        assert_eq!(git(&["branch", "--show-current"]), "topic");
    }

    #[test]
    fn previews_conflicts_on_the_exact_slash_remote_without_touching_local_changes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().to_str().unwrap();
        let git = |args: &[&str]| git_output(path, args).unwrap();
        git(&["init", "-b", "main"]);
        git(&["config", "user.name", "Test User"]);
        git(&["config", "user.email", "test@example.com"]);
        let file = "file [1].txt";
        let write = |content| std::fs::write(temp.path().join(file), content).unwrap();
        write("base\n");
        git(&["add", "--", file]);
        git(&["commit", "-m", "Base"]);
        let base = git(&["rev-parse", "HEAD"]);
        git(&["checkout", "-b", "peer"]);
        write("remote\n");
        git(&["commit", "-am", "Remote edit"]);
        git(&["update-ref", "refs/remotes/team/origin/topic", "HEAD"]);
        git(&["update-ref", "refs/remotes/team/topic", &base]);
        git(&["branch", "team/origin/topic", &base]);

        git(&["checkout", "main"]);
        write("local\n");
        git(&["commit", "-am", "Local edit"]);
        let before = git(&["rev-parse", "HEAD"]);
        let index = git(&["write-tree"]);
        write("unsaved working change\n");

        assert_eq!(
            preview_remote_merge(path, "team/origin/topic", "main").unwrap(),
            MergePreview { conflicts: true, files: vec![file.to_owned()] },
        );
        assert_eq!(
            remote_merge_relation(path, "team/origin/topic", Some("main")).unwrap(),
            RemoteMergeRelation::Diverged,
        );
        assert_eq!(
            preview_remote_merge(path, "team/topic", "main").unwrap(),
            MergePreview { conflicts: false, files: Vec::new() },
        );
        assert!(preview_remote_merge(path, "team/origin/topic~1", "main").is_err());
        assert_eq!(git(&["rev-parse", "HEAD"]), before);
        assert_eq!(git(&["write-tree"]), index);
        assert_eq!(std::fs::read_to_string(temp.path().join(file)).unwrap(), "unsaved working change\n");

        assert!(super::preview_remote_merge_automatically(path, "team/origin/topic", "main").unwrap().conflicts);
        std::fs::write(temp.path().join(".git/info/attributes"), "*.txt merge=record-test\n").unwrap();
        git(&["config", "merge.record-test.driver", "echo ran > .git/merge-driver-ran"]);
        let marker = temp.path().join(".git/merge-driver-ran");
        assert!(super::preview_remote_merge_automatically(path, "team/origin/topic", "main").is_err());
        assert!(!marker.exists());
        assert!(!preview_remote_merge(path, "team/origin/topic", "main").unwrap().conflicts);
        assert!(marker.is_file());
    }

    #[test]
    fn external_diff_and_merge_receive_exact_paths() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("repo with spaces & brackets [test]");
        std::fs::create_dir(&directory).unwrap();
        let path = directory.to_str().unwrap();
        let git = |args: &[&str]| git_output(path, args).unwrap();
        let literal = "file [1].txt";
        let similar = "file 1.txt";
        let write_both = |content| {
            for name in [literal, similar] {
                std::fs::write(directory.join(name), content).unwrap();
            }
        };
        let read_calls = |name| std::fs::read_to_string(directory.join(name)).unwrap();
        git(&["init", "-b", "main"]);
        git(&["config", "user.name", "Test User"]);
        git(&["config", "user.email", "test@example.com"]);
        write_both("base\n");
        git(&["add", "--", literal, similar]);
        git(&["commit", "-m", "Base"]);

        git(&["config", "diff.tool", "record"]);
        git(&["config", "difftool.record.cmd", r#"printf '%s\n' "$MERGED" >> diff-calls"#]);
        write_both("staged\n");
        git(&["add", "--", literal, similar]);
        launch_difftool(path, literal, true).unwrap();
        assert_eq!(read_calls("diff-calls"), format!("{literal}\n"));
        git(&["commit", "-m", "Main"]);

        git(&["checkout", "-b", "side", "HEAD^"]);
        write_both("side\n");
        git(&["commit", "-am", "Side"]);
        assert!(git_output(path, &["merge", "main"]).is_err());
        git(&["config", "merge.tool", "record"]);
        git(&["config", "mergetool.record.trustExitCode", "true"]);
        git(&["config", "mergetool.record.cmd", r#"printf '%s\n' "$MERGED" >> merge-calls && cp -- "$LOCAL" "$MERGED""#]);
        launch_mergetool(path, literal).unwrap();
        assert_eq!(read_calls("merge-calls"), format!("{literal}\n"));
        assert_eq!(git(&["diff", "--name-only", "--diff-filter=U"]), similar);
        assert_eq!(crate::git::read_test_text(directory.join(literal)), "side\n");
    }

    #[test]
    fn dropping_head_and_replaying_it_stashes_only_after_confirmation() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().to_str().unwrap();
        let git = |args: &[&str]| git_output(path, args).unwrap();
        git(&["init"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "core.logAllRefUpdates", "false"]);
        let file = fixture.path().join("tracked");
        std::fs::write(&file, "first\n").unwrap();
        git(&["add", "tracked"]);
        git(&["commit", "-m", "First"]);
        let first = git(&["rev-parse", "HEAD"]);
        std::fs::write(&file, "second\n").unwrap();
        git(&["commit", "-am", "Second"]);
        let second = git(&["rev-parse", "HEAD"]);

        assert!(matches!(head_drop(path, "drop", Some(&second), None, None).unwrap(), HeadDropResult::Done { .. }));
        assert_eq!(git(&["rev-parse", "HEAD"]), first);
        for (action, current, target) in [("undo", &first, &second), ("redo", &second, &first)] {
            let staged = format!("{action} staged\n");
            let working = format!("{action} working\n");
            std::fs::write(&file, &staged).unwrap();
            git(&["add", "tracked"]);
            std::fs::write(&file, &working).unwrap();
            std::fs::write(fixture.path().join("untracked"), action).unwrap();
            let HeadDropResult::NeedsStash { head, reference, target: confirmed_target } = head_drop(path, action, None, None, None).unwrap() else {
                panic!("expected confirmation for {action}");
            };
            assert_eq!(&head, current);
            assert_eq!(git(&["rev-parse", "HEAD"]), head);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), working);
            assert!(head_drop(path, action, Some(&head), Some("refs/heads/wrong"), Some(&confirmed_target)).is_err());
            assert_eq!(&confirmed_target, target);
            assert!(head_drop(path, action, Some(&head), Some(&reference), Some(current)).is_err());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), working);
            assert!(matches!(
                head_drop(path, action, Some(&head), Some(&reference), Some(&confirmed_target)).unwrap(),
                HeadDropResult::Done { .. }
            ));
            assert_eq!(&git(&["rev-parse", "HEAD"]), target);
            assert!(git(&["status", "--porcelain"]).is_empty());
            assert_eq!(git(&["show", "stash@{0}^2:tracked"]), staged.trim_end());
            assert_eq!(git(&["show", "stash@{0}:tracked"]), working.trim_end());
            assert_eq!(git(&["show", "stash@{0}^3:untracked"]), action);
        }
    }

    #[test]
    fn dropping_head_protects_ignored_files_at_destination_paths() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().to_str().unwrap();
        let git = |args: &[&str]| git_output(path, args).unwrap();
        git(&["init"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.com"]);
        let file = fixture.path().join("data");
        std::fs::write(&file, "tracked").unwrap();
        git(&["add", "data"]);
        git(&["commit", "-m", "Track data"]);
        git(&["rm", "data"]);
        std::fs::write(fixture.path().join(".gitignore"), "data\n").unwrap();
        git(&["add", ".gitignore"]);
        git(&["commit", "-m", "Ignore data"]);
        let head = git(&["rev-parse", "HEAD"]);
        std::fs::write(&file, "ignored local content").unwrap();

        assert!(head_drop(path, "drop", Some(&head), None, None).is_err());
        assert_eq!(git(&["rev-parse", "HEAD"]), head);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "ignored local content");

        std::fs::remove_file(&file).unwrap();
        git(&["switch", "--detach", "HEAD^"]);
        git(&["reset", "--keep", &head]);
        std::fs::write(&file, "ignored local content").unwrap();
        let error = undo(path).unwrap_err();
        assert!(error.to_string().contains("would overwrite ignored files"));
        assert_eq!(git(&["rev-parse", "HEAD"]), head);
        assert_eq!(std::fs::read_to_string(file).unwrap(), "ignored local content");
    }

    #[test]
    fn detached_reset_and_rebase_support_repeated_undo_and_redo() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().to_str().unwrap();
        g(dir.path(), &["init", "-q", "-b", "main"]);
        g(dir.path(), &["config", "user.email", "t@t"]);
        g(dir.path(), &["config", "user.name", "t"]);
        g(dir.path(), &["commit", "-qm", "root", "--allow-empty"]);
        g(dir.path(), &["checkout", "--detach"]);
        std::fs::write(dir.path().join("feature"), "feature").unwrap();
        g(dir.path(), &["add", "feature"]);
        g(dir.path(), &["commit", "-qm", "feature"]);
        let original = git_output(p, &["rev-parse", "HEAD"]).unwrap();
        g(dir.path(), &["checkout", "main"]);
        std::fs::write(dir.path().join("base"), "base").unwrap();
        g(dir.path(), &["add", "base"]);
        g(dir.path(), &["commit", "-qm", "base"]);
        let base = git_output(p, &["rev-parse", "HEAD"]).unwrap();
        g(dir.path(), &["checkout", "--detach", &original]);
        reset(p, "HEAD^", "hard").unwrap();
        undo(p).unwrap();
        assert_eq!(git_output(p, &["rev-parse", "HEAD"]).unwrap(), original);
        redo(p).unwrap();
        undo(p).unwrap();
        assert_eq!(git_output(p, &["rev-parse", "HEAD"]).unwrap(), original);

        g(dir.path(), &["rebase", "main"]);
        let rebased = git_output(p, &["rev-parse", "HEAD"]).unwrap();
        assert_ne!(rebased, original);
        undo(p).unwrap();
        assert_eq!(git_output(p, &["rev-parse", "HEAD"]).unwrap(), original);
        assert!(!dir.path().join("base").exists());
        assert!(undo(p).is_err());
        std::fs::write(dir.path().join("feature"), "local edit").unwrap();
        assert!(redo(p).is_err());
        assert_eq!(std::fs::read_to_string(dir.path().join("feature")).unwrap(), "local edit");
        g(dir.path(), &["restore", "feature"]);
        redo(p).unwrap();
        assert_eq!(git_output(p, &["rev-parse", "HEAD"]).unwrap(), rebased);
        assert!(dir.path().join("base").exists());
        assert_eq!(git_output(p, &["rev-parse", "main"]).unwrap(), base);
        assert!(detached_head(p).unwrap());
    }

    #[test]
    fn checks_out_the_reviewed_pull_snapshot_without_a_remote_tracking_branch() {
        let local = tempfile::tempdir().unwrap();
        let server = tempfile::tempdir().unwrap();
        let p = local.path().to_str().unwrap();
        g(server.path(), &["init", "--bare"]);
        g(local.path(), &["init", "-b", "main"]);
        g(local.path(), &["config", "user.name", "Test"]);
        g(local.path(), &["config", "user.email", "test@example.com"]);
        g(local.path(), &["commit", "--allow-empty", "-m", "root"]);
        let root = ref_commit(p, "HEAD").unwrap();
        g(local.path(), &["switch", "-c", "upstream"]);
        std::fs::write(local.path().join("feature"), "reviewed content").unwrap();
        g(local.path(), &["add", "--", "feature"]);
        g(local.path(), &["commit", "-m", "change"]);
        let expected = ref_commit(p, "HEAD").unwrap();
        g(local.path(), &["remote", "add", "base", server.path().to_str().unwrap()]);
        g(local.path(), &["push", "base", "HEAD:refs/pull/42/head"]);
        g(local.path(), &["switch", "main"]);
        assert!(ref_commit(p, "refs/remotes/base/upstream").is_none());

        let credentials = NetworkCredentials::default();
        assert!(fetch_pull_head(p, "base", 42, &root, &credentials).is_err());
        assert!(checkout_pull_head(p, 42, &root, "pr-42", None, false).is_err());
        fetch_pull_head(p, "base", 42, &expected, &credentials).unwrap();
        g(local.path(), &["push", "--force", "base", "main:refs/pull/42/head"]);
        assert!(fetch_pull_head(p, "base", 42, &expected, &credentials).is_err());
        assert_eq!(ref_commit(p, &pull_checkout_ref(42, &expected).unwrap()).as_deref(), Some(expected.as_str()));
        assert!(git_output(p, &["for-each-ref", "refs/gitmage/incoming"]).unwrap().is_empty());
        assert_eq!(ref_commit(p, "HEAD").unwrap(), root);
        assert!(checkout_pull_head(p, 42, &expected, "main", None, false).is_err());
        assert!(checkout_pull_head(p, 42, &expected, "pr-42", None, false).unwrap().is_empty());
        assert_eq!(ref_commit(p, "refs/heads/pr-42").unwrap(), expected);
        assert_eq!(ref_commit(p, "HEAD").unwrap(), expected);
        assert_eq!(std::fs::read_to_string(local.path().join("feature")).unwrap(), "reviewed content");
        assert!(!local.path().join(".git/FETCH_HEAD").exists());
    }

    #[test]
    fn compares_remote_ancestry_against_the_current_or_named_local_branch() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().to_str().unwrap();
        g(dir.path(), &["init", "-b", "main"]);
        g(dir.path(), &["config", "user.name", "Test"]);
        g(dir.path(), &["config", "user.email", "test@example.com"]);
        g(dir.path(), &["commit", "--allow-empty", "-m", "root"]);
        g(dir.path(), &["update-ref", "refs/remotes/origin/behind", "HEAD"]);
        g(dir.path(), &["branch", "side"]);
        g(dir.path(), &["commit", "--allow-empty", "-m", "main"]);
        g(dir.path(), &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        g(dir.path(), &["checkout", "side"]);
        g(dir.path(), &["commit", "--allow-empty", "-m", "side"]);
        g(dir.path(), &["update-ref", "refs/remotes/origin/side", "HEAD"]);
        g(dir.path(), &["checkout", "main"]);
        g(dir.path(), &["commit", "--allow-empty", "-m", "third"]);
        g(dir.path(), &["update-ref", "refs/remotes/origin/ahead", "HEAD"]);
        g(dir.path(), &["reset", "--soft", "HEAD^"]);

        assert_eq!(remote_merge_relation(p, "origin/behind", None).unwrap(), RemoteMergeRelation::Contained);
        assert_eq!(remote_merge_relation(p, "origin/main", None).unwrap(), RemoteMergeRelation::Contained);
        assert_eq!(remote_merge_relation(p, "origin/ahead", None).unwrap(), RemoteMergeRelation::FastForward);
        assert_eq!(remote_merge_relation(p, "origin/side", None).unwrap(), RemoteMergeRelation::Diverged);
        assert_eq!(remote_merge_relation(p, "origin/side", Some("side")).unwrap(), RemoteMergeRelation::Contained);
        assert!(merge_fast_forward(p, "refs/remotes/origin/side").is_err());
        merge_fast_forward(p, "refs/remotes/origin/ahead").unwrap();
        assert_eq!(remote_merge_relation(p, "origin/ahead", None).unwrap(), RemoteMergeRelation::Contained);
    }

    #[test]
    fn undo_reverts_last_commit_keeping_changes() {
        let dir = std::env::temp_dir().join(format!("gitmage-undo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_str().unwrap();
        g(&dir, &["init", "-q"]);
        g(&dir, &["config", "user.email", "t@t"]);
        g(&dir, &["config", "user.name", "t"]);
        std::fs::write(dir.join("f.txt"), "a\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "first"]);
        std::fs::write(dir.join("f.txt"), "b\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "second"]);

        assert!(last_action(p).unwrap().starts_with("commit"));
        assert!(undo(p).unwrap().contains("commit"));

        let head = repo_git_command(&dir)
            .args(["log", "-1", "--format=%s"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&head.stdout).trim(), "first");
        let staged = repo_git_command(&dir)
            .args(["diff", "--cached", "--name-only"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&staged.stdout).trim(), "f.txt");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tag_list_newest_first_and_remote_branch_delete() {
        let dir = std::env::temp_dir().join(format!("gitmage-tags-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_str().unwrap();
        g(&dir, &["init", "-q", "-b", "main"]);
        g(&dir, &["config", "user.email", "t@t"]);
        g(&dir, &["config", "user.name", "t"]);
        std::fs::write(dir.join("f.txt"), "x\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "c1"]);
        g(&dir, &["tag", "v1"]);
        g(&dir, &["tag", "v2"]);
        let tags = tag_list(p).unwrap();
        assert_eq!(tags.len(), 2);
        assert!(tags.contains(&"v1".to_string()) && tags.contains(&"v2".to_string()));

        // bare remote + a pushed branch, then delete it on the remote.
        let bare = dir.join("remote.git");
        g(&dir, &["init", "-q", "--bare", bare.to_str().unwrap()]);
        g(&dir, &["remote", "add", "origin", bare.to_str().unwrap()]);
        g(&dir, &["branch", "feature"]);
        g(&dir, &["push", "-q", "origin", "feature"]);
        branch_delete_remote(p, "origin", "feature", true).unwrap();
        assert!(git_output(bare.to_str().unwrap(), &["show-ref", "--verify", "refs/heads/feature"]).is_ok());
        assert!(!branch_list(p).unwrap().remote.iter().any(|branch| branch == "origin/feature"));
        assert!(branch_delete_remote(p, "origin", "feature", false).is_ok());
        let refs = repo_git_command(&bare)
            .args(["for-each-ref", "--format=%(refname)", "refs/heads"])
            .output()
            .unwrap();
        assert!(!String::from_utf8_lossy(&refs.stdout).contains("feature"));

        g(&dir, &["update-ref", "refs/remotes/old/feature", "HEAD"]);
        branch_delete_remote(p, "old", "feature", false).unwrap();
        assert!(!branch_list(p).unwrap().remote.iter().any(|branch| branch == "old/feature"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_conflict_resolve_round_trip() {
        let dir = std::env::temp_dir().join(format!("gitmage-merge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_str().unwrap();

        g(&dir, &["init", "-q"]);
        g(&dir, &["config", "user.email", "t@t"]);
        g(&dir, &["config", "user.name", "t"]);
        std::fs::write(dir.join("f.txt"), "base\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "base"]);

        // feature branch changes the line one way…
        g(&dir, &["checkout", "-q", "-b", "feature"]);
        std::fs::write(dir.join("f.txt"), "feature\n").unwrap();
        g(&dir, &["commit", "-qam", "feat"]);

        // …the default branch changes the same line differently.
        g(&dir, &["checkout", "-q", "-"]);
        std::fs::write(dir.join("f.txt"), "mainline\n").unwrap();
        g(&dir, &["commit", "-qam", "main change"]);

        // Merge conflicts.
        assert!(merge(p, "feature").is_err(), "merge should conflict");

        let st = crate::git::status(p).unwrap();
        assert!(st.merge_in_progress, "merge should be in progress");
        assert_eq!(st.conflicted.len(), 1, "one conflicted file");

        // Resolve with ours, then complete the merge.
        resolve_side(p, "f.txt", true).unwrap();
        assert_eq!(crate::git::status(p).unwrap().conflicted.len(), 0);
        merge_continue(p).unwrap();

        let done = crate::git::status(p).unwrap();
        assert!(!done.merge_in_progress, "merge complete");
        assert_eq!(crate::git::read_test_text(dir.join("f.txt")), "mainline\n");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_track_ahead_behind() {
        assert_eq!(parse_track("[ahead 1, behind 2]"), (1, 2));
        assert_eq!(parse_track("[ahead 3]"), (3, 0));
        assert_eq!(parse_track("[behind 5]"), (0, 5));
        assert_eq!(parse_track(""), (0, 0));
        assert_eq!(parse_track("[gone]"), (0, 0));
    }

    #[test]
    fn branch_list_local_current_and_remotes() {
        let dir = std::env::temp_dir().join(format!("gitmage-blist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_str().unwrap();
        g(&dir, &["init", "-q", "-b", "main"]);
        g(&dir, &["config", "user.email", "t@t"]);
        g(&dir, &["config", "user.name", "t"]);
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "base"]);
        g(&dir, &["branch", "feature"]);

        let bl = branch_list(p).unwrap();
        assert_eq!(bl.local.len(), 2);
        let main = bl.local.iter().find(|b| b.name == "main").unwrap();
        assert!(main.current, "main is current");
        assert!(bl.local.iter().any(|b| b.name == "feature" && !b.current));
        assert!(bl.remote.is_empty(), "no remotes configured");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cherry_pick_revert_reset_and_sequencer() {
        fn rev(dir: &Path, r: &str) -> String {
            let o = repo_git_command(dir).args(["rev-parse", r]).output().unwrap();
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        }

        let dir = std::env::temp_dir().join(format!("gitmage-seq-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_str().unwrap();
        g(&dir, &["init", "-q"]);
        g(&dir, &["config", "user.email", "t@t"]);
        g(&dir, &["config", "user.name", "t"]);
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "base"]);
        let base = rev(&dir, "HEAD");

        // Side branch adds b.txt.
        g(&dir, &["checkout", "-q", "-b", "feature"]);
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "add b"]);
        let feat = rev(&dir, "HEAD");

        // Cherry-pick brings b.txt onto the base branch.
        g(&dir, &["checkout", "-q", "-"]);
        cherry_pick(p, &feat).unwrap();
        assert!(dir.join("b.txt").exists(), "cherry-pick applied");

        // Revert undoes it.
        revert(p, &rev(&dir, "HEAD")).unwrap();
        assert!(!dir.join("b.txt").exists(), "revert removed b.txt");

        // Reset --hard back to base drops the cherry-pick + revert commits.
        reset(p, &base, "hard").unwrap();
        assert_eq!(rev(&dir, "HEAD"), base, "HEAD reset to base");
        assert!(!dir.join("b.txt").exists());

        // Conflicting cherry-pick leaves a sequencer in progress; abort clears it.
        std::fs::write(dir.join("a.txt"), "mainline\n").unwrap();
        g(&dir, &["commit", "-qam", "main edit"]);
        g(&dir, &["checkout", "-q", "-b", "other", &base]);
        std::fs::write(dir.join("a.txt"), "other\n").unwrap();
        g(&dir, &["commit", "-qam", "other edit"]);
        let other = rev(&dir, "HEAD");
        g(&dir, &["checkout", "-q", "-"]);
        assert!(cherry_pick(p, &other).is_err(), "cherry-pick should conflict");
        assert_eq!(crate::git::status(p).unwrap().sequencer, "cherry-pick");
        sequencer_abort(p, "cherry-pick").unwrap();
        assert_eq!(crate::git::status(p).unwrap().sequencer, "");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rebase_conflict_round_trip() {
        let dir = std::env::temp_dir().join(format!("gitmage-rebase-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_str().unwrap();

        g(&dir, &["init", "-q"]);
        g(&dir, &["config", "user.email", "t@t"]);
        g(&dir, &["config", "user.name", "t"]);
        std::fs::write(dir.join("f.txt"), "base\n").unwrap();
        std::fs::write(dir.join("g.txt"), "g\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "base"]);

        let out = repo_git_command(&dir)
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .output()
            .unwrap();
        let default = String::from_utf8_lossy(&out.stdout).trim().to_string();

        // feature: conflicting change to f.txt + a clean change to g.txt
        g(&dir, &["checkout", "-q", "-b", "feature"]);
        std::fs::write(dir.join("f.txt"), "feature\n").unwrap();
        std::fs::write(dir.join("g.txt"), "g-feature\n").unwrap();
        g(&dir, &["commit", "-qam", "feat"]);

        // default branch changes f.txt differently
        g(&dir, &["checkout", "-q", &default]);
        std::fs::write(dir.join("f.txt"), "mainline\n").unwrap();
        g(&dir, &["commit", "-qam", "main change"]);

        // rebase feature onto default -> conflict on f.txt
        g(&dir, &["checkout", "-q", "feature"]);
        assert!(rebase(p, &default).is_err(), "rebase should conflict");

        let st = crate::git::status(p).unwrap();
        assert!(st.rebase_in_progress, "rebase should be in progress");
        assert_eq!(st.conflicted.len(), 1, "one conflicted file");

        // take "ours" (the rebased-onto side = mainline), continue (g.txt keeps it non-empty)
        resolve_side(p, "f.txt", true).unwrap();
        rebase_continue(p).unwrap();

        let done = crate::git::status(p).unwrap();
        assert!(!done.rebase_in_progress, "rebase complete");
        assert_eq!(crate::git::read_test_text(dir.join("f.txt")), "mainline\n");
        assert_eq!(crate::git::read_test_text(dir.join("g.txt")), "g-feature\n");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn interactive_rebase_squash() {
        let dir = std::env::temp_dir().join(format!("gitmage-irebase-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_str().unwrap();

        g(&dir, &["init", "-q"]);
        g(&dir, &["config", "user.email", "t@t"]);
        g(&dir, &["config", "user.name", "t"]);
        std::fs::write(dir.join("a.txt"), "1\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "base"]);
        std::fs::write(dir.join("a.txt"), "1\n2\n").unwrap();
        g(&dir, &["commit", "-qam", "c2"]);
        std::fs::write(dir.join("a.txt"), "1\n2\n3\n").unwrap();
        g(&dir, &["commit", "-qam", "c3"]);

        let base = {
            let o = repo_git_command(&dir)
                .args(["rev-parse", "HEAD~2"])
                .output()
                .unwrap();
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };

        let items = rebase_todo_commits(p, &base).unwrap();
        assert_eq!(items.len(), 2, "two commits in range");

        // Squash c3 into c2.
        let todo = format!(
            "pick {} {}\nsquash {} {}\n",
            items[0].sha, items[0].subject, items[1].sha, items[1].subject
        );
        rebase_interactive(p, &base, &todo).unwrap();

        let count = {
            let o = repo_git_command(&dir)
                .args(["rev-list", "--count", "HEAD"])
                .output()
                .unwrap();
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        assert_eq!(count, "2", "base + one squashed commit");
        assert_eq!(crate::git::read_test_text(dir.join("a.txt")), "1\n2\n3\n");
        assert!(!crate::git::status(p).unwrap().rebase_in_progress);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn conflict_editor_round_trip() {
        let dir = std::env::temp_dir().join(format!("gitmage-cflt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_str().unwrap();

        g(&dir, &["init", "-q"]);
        g(&dir, &["config", "user.email", "t@t"]);
        g(&dir, &["config", "user.name", "t"]);
        std::fs::write(dir.join("f.txt"), "base\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "base"]);
        g(&dir, &["checkout", "-q", "-b", "feature"]);
        std::fs::write(dir.join("f.txt"), "feature\n").unwrap();
        g(&dir, &["commit", "-qam", "feat"]);
        g(&dir, &["checkout", "-q", "-"]);
        std::fs::write(dir.join("f.txt"), "mainline\n").unwrap();
        g(&dir, &["commit", "-qam", "main change"]);
        assert!(merge(p, "feature").is_err(), "merge should conflict");

        // The working file has conflict markers we can parse + edit.
        let content = conflict_content(p, "f.txt").unwrap();
        assert!(content.contains("<<<<<<<") && content.contains(">>>>>>>"), "markers present");

        // Write a hand-resolved version and mark it resolved.
        write_resolution(p, "f.txt", "resolved\n").unwrap();
        let st = crate::git::status(p).unwrap();
        assert_eq!(st.conflicted.len(), 0, "no conflicts after resolution");
        assert_eq!(std::fs::read_to_string(dir.join("f.txt")).unwrap(), "resolved\n");

        merge_continue(p).unwrap();
        assert!(!crate::git::status(p).unwrap().merge_in_progress, "merge complete");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn https_host_parsing_for_clone_creds() {
        assert_eq!(stored_https_url("https://github.com/o/r.git").as_ref().and_then(reqwest::Url::host_str), Some("github.com"));
        assert_eq!(
            stored_https_url("https://user@gitlab.example.com:8443/o/r.git").as_ref().and_then(reqwest::Url::host_str),
            Some("gitlab.example.com")
        );
        // SSH remotes have no HTTPS host to key a stored password on.
        assert_eq!(stored_https_url("git@github.com:o/r.git"), None);
    }
}

/// Create a branch at `at` (a commit sha or ref), optionally checking it out.
pub fn create_branch_at(path: &str, name: &str, at: &str, checkout: bool) -> AppResult<()> {
    if checkout {
        run(path, &["checkout", "-b", name, at], false)
    } else {
        run(path, &["branch", "--", name, at], false)
    }
}

pub fn branch_delete(path: &str, name: &str, force: bool) -> AppResult<()> {
    run(path, &["branch", if force { "-D" } else { "-d" }, name], false)
}

pub fn branch_rename(path: &str, old: &str, new: &str) -> AppResult<()> {
    run(path, &["branch", "-m", old, new], false)
}

pub fn tag_create(path: &str, name: &str, at: &str) -> AppResult<()> {
    run(path, &["tag", name, at], false)
}

pub fn tag_delete(path: &str, name: &str) -> AppResult<()> {
    run(path, &["tag", "-d", name], false)
}

/// Local branch short names.
pub fn list_branches(path: &str) -> AppResult<Vec<String>> {
    let out = repo_git_command(path)
        .args(["for-each-ref", "--format=%(refname:short)", "refs/heads"])
        .output()
        .map_err(|e| AppError::Git(format!("git: {e}")))?;
    if !out.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect())
}

/// Parse ahead/behind from a `%(upstream:track)` string like "[ahead 1, behind 2]".
fn parse_track(s: &str) -> (u32, u32) {
    let num_after = |kw: &str| -> u32 {
        s.find(kw)
            .and_then(|i| {
                s[i + kw.len()..]
                    .trim_start()
                    .split(|c: char| !c.is_ascii_digit())
                    .next()
            })
            .and_then(|d| d.parse().ok())
            .unwrap_or(0)
    };
    (num_after("ahead "), num_after("behind "))
}

/// Local branches (current + ahead/behind) and remote-tracking branches, for
/// the sidebar explorer (SPEC §6.4).
pub fn branch_list(path: &str) -> AppResult<BranchList> {
    let local_out = repo_git_command(path)
        .args([
            "for-each-ref",
            &format!("--format=%(refname:short){US}%(HEAD){US}%(upstream:track)"),
            "refs/heads",
        ])
        .output()
        .map_err(|e| AppError::Git(format!("git: {e}")))?;
    if !local_out.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&local_out.stderr).trim().to_string(),
        ));
    }
    let mut local = Vec::new();
    for line in String::from_utf8_lossy(&local_out.stdout).lines() {
        let mut f = line.split(US);
        let name = f.next().unwrap_or("").to_string();
        if name.is_empty() {
            continue;
        }
        let current = f.next().unwrap_or("") == "*";
        let (ahead, behind) = parse_track(f.next().unwrap_or(""));
        local.push(LocalBranch { name, current, ahead, behind });
    }

    let remote_out = repo_git_command(path)
        .args(["for-each-ref", "--format=%(refname:short)", "refs/remotes"])
        .output()
        .map_err(|e| AppError::Git(format!("git: {e}")))?;
    let remote = String::from_utf8_lossy(&remote_out.stdout)
        .lines()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && !s.ends_with("/HEAD"))
        .collect();

    Ok(BranchList { local, remote })
}
