use std::collections::BTreeSet;
use std::time::Duration;

use reqwest::{Client, Url};
use serde::Serialize;
use serde_json::Value;

use super::api::{bb_pull, get_json};
use super::KEYCHAIN_SERVICE;
use crate::error::{AppError, AppResult};
use crate::model::ForgePull;

const API: &str = "https://api.bitbucket.org/2.0/";
pub const PERSONAL_GIT_AUTH_CONFIG: &str = "gitmage.bitbucketPersonalAuth";

#[derive(Default, Serialize)]
pub struct MyPullRequests {
    pulls: Vec<ForgePull>,
    errors: Vec<String>,
}

fn entry() -> AppResult<crate::credentials::Entry> {
    crate::credentials::Entry::new(KEYCHAIN_SERVICE, "bitbucket:personal")
        .map_err(|error| AppError::Msg(format!("Bitbucket keychain: {error}")))
}

pub fn connected() -> AppResult<bool> {
    match entry()?.get_password() {
        Ok(_) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(error) => Err(AppError::Msg(format!("Bitbucket keychain: {error}"))),
    }
}

pub fn disconnect() -> AppResult<()> {
    match entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(AppError::Msg(format!("Bitbucket keychain: {error}"))),
    }
}

fn client() -> AppResult<Client> {
    crate::http::client_builder()
        .user_agent("GitMage")
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|error| AppError::Msg(format!("Bitbucket client: {error}")))
}

fn api_url(parts: &[&str]) -> AppResult<Url> {
    let mut url = Url::parse(API).map_err(|error| AppError::Msg(error.to_string()))?;
    url.path_segments_mut()
        .map_err(|_| AppError::Msg("Invalid Bitbucket API URL".into()))?
        .pop_if_empty()
        .extend(parts);
    Ok(url)
}

fn next_page(link: &str) -> AppResult<Url> {
    let invalid = || AppError::Msg("Bitbucket returned an invalid pagination link".into());
    let url = Url::parse(link).map_err(|_| invalid())?;
    if url.scheme() != "https"
        || url.host_str() != Some("api.bitbucket.org")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || !url.path().starts_with("/2.0/")
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    Ok(url)
}

async fn get(client: &Client, token: &str, url: Url) -> AppResult<Value> {
    get_json(
        client
            .get(url)
            .bearer_auth(token)
            .header("Accept", "application/json"),
    )
    .await
}

async fn current_user(client: &Client, token: &str) -> AppResult<String> {
    let profile = get(client, token, api_url(&["user"])?).await?;
    profile["uuid"].as_str().filter(|id| !id.is_empty()).map(str::to_owned)
        .ok_or_else(|| AppError::Msg("Bitbucket did not return a user. Use a personal API token with read:user:bitbucket scope".into()))
}

fn unpack_page(page: Value) -> AppResult<(Vec<Value>, Option<Url>)> {
    let Some(values) = page["values"].as_array() else {
        return Err(AppError::Msg("Bitbucket did not return a list".into()));
    };
    let next = match page.get("next") {
        None | Some(Value::Null) => None,
        Some(Value::String(link)) => Some(next_page(link)?),
        _ => {
            return Err(AppError::Msg(
                "Bitbucket returned an invalid pagination link".into(),
            ))
        }
    };
    Ok((values.clone(), next))
}

async fn pages(client: &Client, token: &str, mut url: Url) -> AppResult<Vec<Value>> {
    let mut values = Vec::new();
    let mut seen = BTreeSet::new();
    loop {
        if !seen.insert(url.clone()) {
            return Err(AppError::Msg("Bitbucket repeated a results page".into()));
        }
        let (page, next) = unpack_page(get(client, token, url).await?)?;
        values.extend(page);
        match next {
            Some(next) => url = next,
            None => return Ok(values),
        }
    }
}

pub async fn connect(token: &str) -> AppResult<()> {
    let token = token.trim();
    if token.is_empty() || token.bytes().any(|byte| !byte.is_ascii_graphic()) {
        return Err(AppError::Msg("Enter a Bitbucket personal API token".into()));
    }
    let client = client()?;
    current_user(&client, token).await?;
    unpack_page(get(&client, token, api_url(&["user", "workspaces"])?).await?)?;
    entry()?
        .set_password(token)
        .map_err(|error| AppError::Msg(format!("Bitbucket keychain: {error}")))
}

fn web_pull_url(value: &str, number: i64) -> bool {
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    let Some(segments) = url.path_segments() else {
        return false;
    };
    let path = segments.collect::<Vec<_>>();
    let safe_slug = |slug: &str| {
        !slug.is_empty()
            && slug
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    };
    url.scheme() == "https"
        && url.host_str() == Some("bitbucket.org")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && number > 0
        && matches!(path.as_slice(), [workspace, repo, "pull-requests", id]
            if safe_slug(workspace) && safe_slug(repo) && id.parse::<i64>() == Ok(number))
        && url.as_str() == value
}

async fn workspace_pulls(
    client: &Client,
    token: &str,
    workspace: &str,
    user: &str,
) -> AppResult<Vec<ForgePull>> {
    let mut url = api_url(&["workspaces", workspace, "pullrequests", user])?;
    url.query_pairs_mut()
        .append_pair("state", "OPEN")
        .append_pair("pagelen", "50");
    pages(client, token, url)
        .await?
        .iter()
        .map(bb_pull)
        .filter(|pull| pull.state == "open")
        .map(|pull| {
            if web_pull_url(&pull.url, pull.number) {
                Ok(pull)
            } else {
                Err(AppError::Msg(
                    "Bitbucket returned an invalid pull request URL".into(),
                ))
            }
        })
        .collect()
}

fn personal_token() -> AppResult<String> {
    entry()?.get_password().map_err(|error| match error {
        keyring::Error::NoEntry => {
            AppError::Msg("Connect a personal Bitbucket API token first".into())
        }
        _ => AppError::Msg(format!("Bitbucket keychain: {error}")),
    })
}

async fn workspace_names(client: &Client, token: &str) -> AppResult<Vec<String>> {
    let workspaces = pages(client, token, api_url(&["user", "workspaces"])?).await?;
    Ok(workspaces
        .iter()
        .map(|record| {
            record
                .pointer("/workspace/slug")
                .and_then(Value::as_str)
                .filter(|slug| !slug.is_empty())
                .ok_or_else(|| {
                    AppError::Msg("Bitbucket returned a workspace without a slug".into())
                })
        })
        .collect::<AppResult<BTreeSet<_>>>()?
        .into_iter()
        .map(str::to_owned)
        .collect())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CloneRepository {
    full_name: String,
    url: String,
}

#[derive(Default, Serialize)]
pub struct CloneRepositories {
    repositories: Vec<CloneRepository>,
    errors: Vec<String>,
}

fn slug(part: &str) -> bool {
    !matches!(part, "" | "." | "..")
        && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn clone_repository(workspace: &str, value: &Value) -> AppResult<CloneRepository> {
    let identity = value["full_name"].as_str()
        .and_then(|name| name.split_once('/'))
        .filter(|(owner, repo)| *owner == workspace && slug(owner) && slug(repo));
    let (owner, repo) = identity
        .ok_or_else(|| AppError::Msg("Bitbucket returned an invalid repository name".into()))?;
    Ok(CloneRepository {
        full_name: format!("{owner}/{repo}"),
        url: format!("https://bitbucket.org/{owner}/{repo}.git"),
    })
}

pub fn clone_token(url: &str) -> AppResult<String> {
    let valid = Url::parse(url).ok().is_some_and(|url| {
        let path: Vec<_> = url.path().trim_start_matches('/').split('/').collect();
        url.scheme() == "https"
            && url.host_str() == Some("bitbucket.org")
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && matches!(path.as_slice(), [workspace, repository]
                if slug(workspace) && repository.strip_suffix(".git").is_some_and(slug))
    });
    if !valid {
        return Err(AppError::Msg("The Bitbucket token can only clone a Bitbucket Cloud HTTPS repository".into()));
    }
    personal_token()
}

fn personal_git_auth_enabled(path: &str) -> AppResult<bool> {
    let output = crate::git::cmd::repo_git_command(path)
        .args(["config", "--local", "--bool", "--get", PERSONAL_GIT_AUTH_CONFIG])
        .output()?;
    Ok(output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "true")
}

pub fn git_token(path: &str) -> AppResult<Option<String>> {
    if !personal_git_auth_enabled(path)? || !super::has_https_remote(path, "bitbucket.org")? {
        return Ok(None);
    }
    match entry()?.get_password() {
        Ok(token) => Ok(Some(token)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(AppError::Msg(format!("Bitbucket keychain: {error}"))),
    }
}

pub async fn clone_repositories() -> AppResult<CloneRepositories> {
    let token = personal_token()?;
    let client = client()?;
    let workspaces = workspace_names(&client, &token).await?;
    let mut result = CloneRepositories::default();
    for workspace in workspaces {
        let url = api_url(&["repositories", &workspace])?;
        match pages(&client, &token, url).await {
            Ok(values) => {
                for value in values {
                    match clone_repository(&workspace, &value) {
                        Ok(repository) => result.repositories.push(repository),
                        Err(error) => result.errors.push(format!("{workspace} — {error}")),
                    }
                }
            }
            Err(error) => result.errors.push(format!("{workspace} — {error}")),
        }
    }
    result.repositories.sort_by(|left, right| left.full_name.cmp(&right.full_name));
    result.repositories.dedup_by(|left, right| left.full_name == right.full_name);
    Ok(result)
}

pub async fn my_pulls() -> AppResult<MyPullRequests> {
    let token = personal_token()?;
    let client = client()?;
    let user = current_user(&client, &token).await?;
    let names = workspace_names(&client, &token).await?;

    let mut result = MyPullRequests::default();
    for batch in names.chunks(4) {
        let requests = batch
            .iter()
            .map(|workspace| {
                let client = client.clone();
                let token = token.clone();
                let user = user.clone();
                let workspace = workspace.to_string();
                tauri::async_runtime::spawn(async move {
                    workspace_pulls(&client, &token, &workspace, &user).await
                })
            })
            .collect::<Vec<_>>();
        for (workspace, request) in batch.iter().zip(requests) {
            match request.await {
                Ok(Ok(pulls)) => result.pulls.extend(pulls),
                Ok(Err(error)) => result.errors.push(format!("{workspace} — {error}")),
                Err(error) => result.errors.push(format!("{workspace} — {error}")),
            }
        }
    }
    result.pulls.sort_by(|left, right| {
        right
            .updated
            .cmp(&left.updated)
            .then_with(|| left.url.cmp(&right.url))
    });
    let mut seen = BTreeSet::new();
    result.pulls.retain(|pull| seen.insert(pull.url.clone()));
    Ok(result)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn clone_list_uses_repository_identity_instead_of_external_links() {
        let value = json!({
            "full_name": "team/private-repo",
            "links": {"clone":[{"name":"https","href":"https://other.example/repo"}]}
        });
        let repository = clone_repository("team", &value).unwrap();
        assert_eq!(repository.url, "https://bitbucket.org/team/private-repo.git");
        assert!(clone_repository("other", &value).is_err());
        assert!(clone_repository("team", &json!({"full_name":"team/.."})).is_err());
        assert!(clone_token("https://other.example/team/private-repo.git").is_err());
        assert!(clone_token("http://bitbucket.org/team/private-repo.git").is_err());
    }

    #[test]
    fn only_follows_pagination_links_on_the_bitbucket_api_origin() {
        let start = api_url(&["workspaces", "one-team", "pullrequests", "{user-id}"]).unwrap();
        assert_eq!(
            start.as_str(),
            "https://api.bitbucket.org/2.0/workspaces/one-team/pullrequests/%7Buser-id%7D"
        );
        let link = "https://api.bitbucket.org/2.0/user/workspaces?cursor=abc";
        let (values, next) = unpack_page(json!({
            "values": [{"workspace":{"slug":"one-team"}}],
            "next": link
        }))
        .unwrap();
        assert_eq!(values[0]["workspace"]["slug"], "one-team");
        assert_eq!(next.unwrap().as_str(), link);
        assert!(unpack_page(json!({"values": []})).unwrap().1.is_none());
        for malformed in [
            "https://api.bitbucket.org.example.com/2.0/user/workspaces",
            "http://api.bitbucket.org/2.0/user/workspaces",
            "https://account@api.bitbucket.org/2.0/user/workspaces",
            "https://api.bitbucket.org:8443/2.0/user/workspaces",
        ] {
            assert!(unpack_page(json!({"values": [], "next": malformed})).is_err());
        }
    }

    #[test]
    fn validates_browser_links_and_keeps_repository_identity() {
        let url = "https://bitbucket.org/team/repo/pull-requests/3";
        let pull = bb_pull(&json!({
            "id": 3, "links":{"html":{"href":url}},
            "destination":{"repository":{"full_name":"team/repo"}}
        }));
        assert_eq!(pull.base_repository.as_deref(), Some("team/repo"));
        assert!(web_pull_url(url, 3));
        assert!(!web_pull_url(url, 4));
        assert!(!web_pull_url(
            "https://bitbucket.org/team/repo/pull-requests/3?x=y",
            3
        ));
        assert!(!web_pull_url(
            "https://example.com/team/repo/pull-requests/3",
            3
        ));
    }
}
