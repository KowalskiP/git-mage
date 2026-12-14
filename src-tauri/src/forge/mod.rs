//! Code-hosting integrations (SPEC §M6): detect the provider from a repo's
//! remote, store per-provider personal access tokens in the system keychain,
//! and fetch pull/merge requests and issues from GitHub, GitLab and Bitbucket.
//!
//! Tokens never touch our SQLite/config — they live only in the OS keychain
//! (Keychain / Credential Manager / Secret Service) via the `keyring` crate.

pub mod azure_devops;
pub mod bitbucket;
pub mod bitbucket_ssh;
pub mod cloud_patches;
pub mod jira;
pub mod gitlab_oauth;
pub mod github_oauth;
pub mod ssh;
mod api;

pub use api::{fetch_pull_merge_options, merge_pull, PullMergeMethod, PullMergeOptions, PullMergeTarget};
pub use api::{change_pull_field, fetch_pull_field_options, fetch_pull_fields, PullField, PullFieldOption, PullFields, create_pull, fetch_issues, fetch_pull_diff, fetch_pulls};
pub use api::{PullDiff, PullDiffSource};
pub use api::{github_clone_repositories, github_clone_url, gitlab_clone_repositories, gitlab_clone_url, HostedCloneRepository};

use crate::git::cmd::repo_git_command;

use crate::error::{AppError, AppResult};
use crate::model::ForgeInfo;

pub(crate) const KEYCHAIN_SERVICE: &str = "dev.gitmage.desktop";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Provider {
    GitHub,
    GitLab,
    Bitbucket,
}

impl Provider {
    pub fn key(self) -> &'static str {
        match self {
            Provider::GitHub => "github",
            Provider::GitLab => "gitlab",
            Provider::Bitbucket => "bitbucket",
        }
    }

    pub fn from_key(s: &str) -> Option<Provider> {
        match s {
            "github" => Some(Provider::GitHub),
            "gitlab" => Some(Provider::GitLab),
            "bitbucket" => Some(Provider::Bitbucket),
            _ => None,
        }
    }

    fn from_host(host: &str) -> Option<Provider> {
        let h = host.to_lowercase();
        if h == "github.com" {
            Some(Provider::GitHub)
        } else if h.contains("gitlab") {
            Some(Provider::GitLab)
        } else if h.contains("bitbucket") {
            Some(Provider::Bitbucket)
        } else {
            None
        }
    }
}

/// A repo's remote location, parsed from its origin URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoRef {
    pub provider: Provider,
    pub host: String,
    pub owner: String,
    /// Everything after the owner — usually the repo name, but may include
    /// GitLab subgroups (e.g. "group/sub/project").
    pub repo: String,
}

#[derive(serde::Deserialize)]
pub struct PullRepository {
    provider: String,
    host: String,
    owner: String,
    repo: String,
}

impl PullRepository {
    pub fn verify(&self, reference: &RepoRef) -> AppResult<()> {
        if self.provider != reference.provider.key() || self.host != reference.host
            || self.owner != reference.owner || self.repo != reference.repo
        {
            return Err(AppError::Msg("The pull request repository changed. Reopen the form for the new repository.".into()));
        }
        Ok(())
    }
}

impl RepoRef {
    /// Full project path "owner/repo" (handles GitLab subgroups).
    pub fn full_path(&self) -> String {
        format!("{}/{}", self.owner, self.repo)
    }
}

/// Parse an SSH or HTTPS git remote URL into (host, path-without-.git).
fn parse_remote_url(url: &str) -> Option<(String, String)> {
    let url = url.trim();
    let (host, path) = if let Some(rest) = url.strip_prefix("git@") {
        // scp-style: git@host:owner/repo.git
        let (host, path) = rest.split_once(':')?;
        (host.to_string(), path.to_string())
    } else if let Some(rest) = url.strip_prefix("ssh://") {
        // ssh://git@host[:port]/owner/repo.git
        let rest = rest.split_once('@').map(|(_, r)| r).unwrap_or(rest);
        let (hostport, path) = rest.split_once('/')?;
        let host = hostport.split(':').next().unwrap_or(hostport);
        (host.to_string(), path.to_string())
    } else {
        let remote = reqwest::Url::parse(url).ok()?;
        if !matches!(remote.scheme(), "https" | "http") || remote.query().is_some() || remote.fragment().is_some() {
            return None;
        }
        let mut host = remote.host_str()?.to_owned();
        if let Some(port) = remote.port() {
            host.push_str(&format!(":{port}"));
        }
        (host, remote.path().to_owned())
    };

    let path = path.trim_matches('/').trim_end_matches(".git").to_string();
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some((host, path))
}

/// The origin remote URL (falls back to the first configured remote).
fn primary_remote(path: &str) -> Option<(String, String)> {
    let get_url = |name: &str| {
        repo_git_command(path)
            .args(["remote", "get-url", name])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
    };
    if let Some(url) = get_url("origin") {
        return Some(("origin".to_owned(), url));
    }
    let out = repo_git_command(path).args(["remote"]).output().ok()?;
    let listing = String::from_utf8_lossy(&out.stdout);
    let name = listing.lines().next()?.trim();
    if name.is_empty() {
        return None;
    }
    get_url(name).map(|url| (name.to_owned(), url))
}

pub(crate) fn remote_url(path: &str) -> Option<String> {
    primary_remote(path).map(|(_, url)| url)
}

pub(crate) fn primary_remote_name(path: &str) -> Option<String> {
    primary_remote(path).map(|(name, _)| name)
}

/// Parse a remote into a RepoRef (None when there's no remote or the host is
/// not a recognised forge).
#[cfg(test)]
fn parse_repo_ref(url: &str) -> Option<RepoRef> {
    repo_ref(url, None)
}

fn https_authority(host: &str) -> Option<reqwest::Url> {
    let server = reqwest::Url::parse(&format!("https://{host}")).ok()?;
    if server.path() != "/" || !server.username().is_empty() || server.password().is_some()
        || server.query().is_some() || server.fragment().is_some()
        || !host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
    {
        return None;
    }
    Some(server)
}

pub(crate) fn repo_ref(url: &str, enterprise_host: Option<&str>) -> Option<RepoRef> {
    let (host, path) = parse_remote_url(url)?;
    let server = https_authority(&host)?;
    let ssh = url.trim().starts_with("git@") || url.trim().starts_with("ssh://");
    let enterprise = enterprise_host.filter(|host| {
        https_authority(host).is_some_and(|enterprise| {
            enterprise.host_str() == server.host_str()
                && (ssh || enterprise.port_or_known_default() == server.port_or_known_default())
        })
    });
    let (provider, host) = if let Some(enterprise) = enterprise {
        (Provider::GitHub, enterprise.to_ascii_lowercase())
    } else {
        (Provider::from_host(&host)?, host.to_ascii_lowercase())
    };
    let (owner, repo) = path.split_once('/')?;
    if owner.is_empty() || repo.is_empty() {
        return None;
    }
    Some(RepoRef {
        provider,
        host,
        owner: owner.to_string(),
        repo: repo.to_string(),
    })
}

/// Detect the forge for a repo, including whether a token is stored.
pub fn detect(path: &str) -> ForgeInfo {
    let blank = || ForgeInfo {
        provider: String::new(),
        host: String::new(),
        remote_name: String::new(),
        owner: String::new(),
        repo: String::new(),
        has_token: false,
    };
    let Some((remote_name, url)) = primary_remote(path) else { return blank() };
    let Some(rr) = repo_ref(&url, enterprise_host(path).as_deref()) else {
        // Known remote but unrecognised host — surface host for context.
        if let Some((host, _)) = parse_remote_url(&url) {
            return ForgeInfo { host, remote_name, ..blank() };
        }
        return blank();
    };
    ForgeInfo {
        provider: rr.provider.key().to_string(),
        host: rr.host.clone(),
        remote_name,
        owner: rr.owner.clone(),
        repo: rr.repo.clone(),
        has_token: repo_token(&rr).is_some(),
    }
}

fn entry(provider: Provider) -> AppResult<crate::credentials::Entry> {
    crate::credentials::Entry::new(KEYCHAIN_SERVICE, provider.key())
        .map_err(|e| AppError::Msg(format!("keychain: {e}")))
}

/// Read a stored token, or None if absent.
pub fn get_token(provider: Provider) -> Option<String> {
    entry(provider).ok()?.get_password().ok()
}

pub fn set_token(provider: Provider, token: &str) -> AppResult<()> {
    entry(provider)?
        .set_password(token)
        .map_err(|e| AppError::Msg(format!("keychain set: {e}")))
}

pub fn clear_token(provider: Provider) -> AppResult<()> {
    match entry(provider)?.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(AppError::Msg(format!("keychain clear: {e}"))),
    }
}

const ENTERPRISE_HOST_CONFIG: &str = "gitmage.githubEnterpriseHost";

fn enterprise_host(path: &str) -> Option<String> {
    let output = repo_git_command(path).args(["config", "--local", "--get", ENTERPRISE_HOST_CONFIG]).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_ascii_lowercase())
}

fn enterprise_entry(host: &str) -> AppResult<crate::credentials::Entry> {
    crate::credentials::Entry::new(KEYCHAIN_SERVICE, &format!("github-enterprise:{host}"))
        .map_err(|error| AppError::Msg(format!("keychain: {error}")))
}

pub fn repo_token(repo: &RepoRef) -> Option<String> {
    if repo.provider == Provider::GitHub && repo.host != "github.com" {
        return enterprise_entry(&repo.host).ok()?.get_password().ok();
    }
    get_token(repo.provider)
}

pub async fn connect_enterprise(path: &str, host: &str, token: &str) -> AppResult<()> {
    let host = host.to_ascii_lowercase();
    let remote = remote_url(path).ok_or_else(|| AppError::Msg("No configured remote".into()))?;
    let repo = repo_ref(&remote, Some(&host))
        .filter(|repo| repo.provider == Provider::GitHub && repo.host == host && repo.host != "github.com")
        .ok_or_else(|| AppError::Msg("The GitHub Enterprise host must match the repository remote".into()))?;
    api::verify_enterprise_token(&repo, token).await?;
    if remote_url(path).as_deref() != Some(&remote) {
        return Err(AppError::Msg("The repository remote changed during sign-in".into()));
    }
    enterprise_entry(&host)?.set_password(token)
        .map_err(|error| AppError::Msg(format!("keychain set: {error}")))?;
    let output = repo_git_command(path).args(["config", "--local", ENTERPRISE_HOST_CONFIG, &host]).output()?;
    if !output.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
    }
    Ok(())
}

pub fn clear_repo_token(repo: &RepoRef) -> AppResult<()> {
    if repo.provider != Provider::GitHub || repo.host == "github.com" {
        return clear_token(repo.provider);
    }
    match enterprise_entry(&repo.host)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(AppError::Msg(format!("keychain clear: {error}"))),
    }
}

/// Username git should use with a forge personal access token over HTTPS.
fn https_user(p: Provider) -> &'static str {
    match p {
        Provider::GitHub => "x-access-token",
        Provider::GitLab => "oauth2",
        Provider::Bitbucket => "x-token-auth",
    }
}

/// A stored personal token and the HTTPS authority Git may send it to.
pub fn https_token(path: &str) -> Option<(String, &'static str, String)> {
    let rr = require_ref(path).ok()?;
    if !has_https_remote(path, &rr.host).ok()? {
        return None;
    }
    let token = repo_token(&rr)?;
    if rr.provider == Provider::GitLab && gitlab_oauth::is_oauth_credential(&token) {
        return None;
    }
    if rr.provider == Provider::GitHub && github_oauth::is_oauth_credential(&token) {
        return None;
    }
    Some((rr.host, https_user(rr.provider), token))
}

fn has_https_remote(path: &str, host: &str) -> AppResult<bool> {
    let expected = https_authority(host).ok_or_else(|| AppError::Msg("Invalid Git HTTPS authority".into()))?;
    let output = crate::git::cmd::repo_git_command(path)
        .args(["remote", "-v"])
        .output()?;
    Ok(output.status.success()
        && String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.split_ascii_whitespace().nth(1))
            .any(|value| {
                reqwest::Url::parse(value).is_ok_and(|url| {
                    url.scheme() == "https"
                        && url.host_str() == expected.host_str()
                        && url.port_or_known_default() == expected.port_or_known_default()
                })
            }))
}

/// The repo remote's (host, scheme) where scheme is "https" or "ssh". None when
/// there's no remote or the URL can't be parsed. Used to decide which kind of
/// credential (HTTPS password vs SSH passphrase) applies.
pub fn remote_host_scheme(path: &str) -> Option<(String, String)> {
    let url = remote_url(path)?;
    let scheme = if url.starts_with("https://") || url.starts_with("http://") {
        "https"
    } else {
        // git@host:… and ssh://… both authenticate over SSH.
        "ssh"
    };
    let (host, _) = parse_remote_url(&url)?;
    Some((host, scheme.to_string()))
}

/// Resolve a repo path to its RepoRef, erroring if unsupported.
pub fn require_ref(path: &str) -> AppResult<RepoRef> {
    remote_url(path)
        .as_deref()
        .and_then(|url| repo_ref(url, enterprise_host(path).as_deref()))
        .ok_or_else(|| AppError::Msg("no supported forge remote for this repo".into()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_a_pull_request_draft_for_a_different_repository() {
        let expected = super::PullRepository {
            provider: "github".into(),
            host: "github.com".into(),
            owner: "team".into(),
            repo: "project".into(),
        };
        let matching = super::parse_repo_ref("https://github.com/team/project").unwrap();
        let other = super::parse_repo_ref("https://github.com/team/mirror").unwrap();
        assert!(expected.verify(&matching).is_ok());
        assert!(expected.verify(&other).is_err());
    }

    #[test]
    fn detected_forge_reports_the_remote_used_to_resolve_the_repository() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().to_str().unwrap();
        let git = |args: &[&str]| {
            assert!(super::repo_git_command(path).args(args).output().unwrap().status.success());
        };
        git(&["init"]);
        git(&["remote", "add", "team/origin", "https://team.example.invalid/group/project"]);
        assert_eq!(super::detect(path).remote_name, "team/origin");

        git(&["remote", "add", "origin", "https://mirror.example.invalid/group/project"]);
        let detected = super::detect(path);
        assert_eq!(detected.remote_name, "origin");
        assert_eq!(detected.host, "mirror.example.invalid");
    }

    use super::*;

    #[test]
    fn parse_ssh_scp_style() {
        let rr = parse_repo_ref("git@bitbucket.org:vallettasoftwarecom/done-it-ai.git").unwrap();
        assert_eq!(rr.provider, Provider::Bitbucket);
        assert_eq!(rr.host, "bitbucket.org");
        assert_eq!(rr.owner, "vallettasoftwarecom");
        assert_eq!(rr.repo, "done-it-ai");
        assert_eq!(rr.full_path(), "vallettasoftwarecom/done-it-ai");
    }

    #[test]
    fn parse_https_github() {
        let rr = parse_repo_ref("https://github.com/anthropics/claude-code.git").unwrap();
        assert_eq!(rr.provider, Provider::GitHub);
        assert_eq!(rr.owner, "anthropics");
        assert_eq!(rr.repo, "claude-code");
    }

    #[test]
    fn parse_https_with_user() {
        let rr = parse_repo_ref("https://user@gitlab.com/group/project.git").unwrap();
        assert_eq!(rr.provider, Provider::GitLab);
        assert_eq!(rr.owner, "group");
        assert_eq!(rr.repo, "project");
    }

    #[test]
    fn parse_ssh_url_style_with_port() {
        let rr = parse_repo_ref("ssh://git@gitlab.com:22/group/sub/project.git").unwrap();
        assert_eq!(rr.provider, Provider::GitLab);
        assert_eq!(rr.owner, "group");
        assert_eq!(rr.repo, "sub/project", "subgroups preserved in repo path");
        assert_eq!(rr.full_path(), "group/sub/project");
    }

    #[test]
    fn unknown_host_is_none() {
        assert!(parse_repo_ref("git@example.com:owner/repo.git").is_none());
    }

    #[test]
    fn enterprise_requires_matching_opt_in_and_keeps_server_identity() {
        let url = "https://git.example.test:8443/org/repo.git";
        assert!(repo_ref(url, Some("git.example.test")).is_none());
        let enterprise = repo_ref(url, Some("git.example.test:8443")).unwrap();
        assert_eq!(enterprise.provider, Provider::GitHub);
        assert_eq!(enterprise.host, "git.example.test:8443");
        assert_eq!(enterprise.full_path(), "org/repo");
        assert!(parse_repo_ref("https://github.com.evil.test/o/r.git").is_none());
        assert_eq!(
            repo_ref("git@git.example.test:org/repo.git", Some("git.example.test"))
                .unwrap().host,
            "git.example.test"
        );
        for ssh in ["git@git.example.test:org/repo.git", "ssh://git@git.example.test:2222/org/repo.git"] {
            assert_eq!(repo_ref(ssh, Some("git.example.test:8443")).unwrap(), enterprise);
        }
        assert!(repo_ref("git@git.example.test.other:org/repo.git", Some("git.example.test:8443")).is_none());
        assert!(repo_ref("https://git.example.test:9443/org/repo.git", Some("git.example.test:8443")).is_none());
    }

    #[test]
    fn non_url_is_none() {
        assert!(parse_repo_ref("not a url").is_none());
    }

    #[test]
    fn https_token_gating_without_keychain() {
                let dir = std::env::temp_dir().join(format!("gitmage-askpass-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_str().unwrap();
        let g = |args: &[&str]| {
            repo_git_command(&dir).args(args).output().unwrap();
        };
        g(&["init", "-q"]);

        // SSH-only remotes use the SSH agent, without a keychain lookup.
        g(&["remote", "add", "origin", "git@github.com:o/r.git"]);
        assert!(https_token(p).is_none());

        // HTTPS on an unrecognised host → None before any keychain lookup.
        g(&["remote", "set-url", "origin", "https://example.com/o/r.git"]);
        assert!(https_token(p).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
