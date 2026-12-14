//! Forge REST clients (SPEC §M6). Fetches open pull/merge requests and issues
//! from GitHub, GitLab and Bitbucket. JSON→model mapping is factored into pure
//! functions so it can be unit-tested without the network.

use reqwest::RequestBuilder;
use serde_json::Value;

use crate::error::{AppError, AppResult};
use crate::forge::{Provider, RepoRef};
use crate::model::{ForgeIssue, ForgePull};

fn client(repo: &RepoRef) -> AppResult<reqwest::Client> {
    let builder = crate::http::client_builder().user_agent("GitMage");
    let builder = if repo.provider == Provider::GitHub && repo.host != "github.com" {
        builder.redirect(reqwest::redirect::Policy::none())
    } else {
        builder
    };
    builder.build()
        .map_err(|e| AppError::Msg(format!("http: {e}")))
}

pub(super) async fn get_json(req: RequestBuilder) -> AppResult<Value> {
    let resp = req.send().await.map_err(|e| AppError::Msg(format!("request: {e}")))?;
    decode_json(resp).await
}

pub(super) async fn decode_json(resp: reqwest::Response) -> AppResult<Value> {
    let status = resp.status();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(AppError::ForgeUnauthorized);
    }
    let text = resp.text().await.map_err(|e| AppError::Msg(format!("read: {e}")))?;
    if !status.is_success() {
        let msg = match status.as_u16() {
            403 => "Access denied — check the token scopes and repository permissions".to_string(),
            404 => "not found — repo missing, private, or feature disabled".to_string(),
            _ => format!("{status} — {}", text.chars().take(200).collect::<String>()),
        };
        return Err(AppError::Msg(msg));
    }
    serde_json::from_str(&text).map_err(|e| AppError::Msg(format!("parse: {e}")))
}

// ---- small Value accessors ----

fn s(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}
fn i(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(0)
}
fn b(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}
/// Nested string lookup, e.g. path(v, &["author", "login"]).
fn path(v: &Value, keys: &[&str]) -> String {
    let mut cur = v;
    for k in keys {
        match cur.get(k) {
            Some(next) => cur = next,
            None => return String::new(),
        }
    }
    cur.as_str().unwrap_or("").to_string()
}

fn as_array(v: &Value) -> Vec<Value> {
    v.as_array().cloned().unwrap_or_default()
}
/// Bitbucket/GitLab paginate under a "values" key; GitHub returns a bare array.
fn list(v: &Value) -> Vec<Value> {
    if let Some(values) = v.get("values") {
        as_array(values)
    } else {
        as_array(v)
    }
}

// ---- GitHub ----

fn gh_pull(v: &Value) -> ForgePull {
    ForgePull {
        number: i(v, "number"),
        title: s(v, "title"),
        author: path(v, &["user", "login"]),
        state: if v.get("merged_at").map(|m| !m.is_null()).unwrap_or(false) {
            "merged".into()
        } else {
            s(v, "state")
        },
        draft: b(v, "draft"),
        url: s(v, "html_url"),
        source: path(v, &["head", "ref"]),
        head_sha: v.pointer("/head/sha").and_then(Value::as_str).map(str::to_owned),
        base_sha: v.pointer("/base/sha").and_then(Value::as_str).map(str::to_owned),
        head_repository: v.pointer("/head/repo/full_name").and_then(Value::as_str).map(str::to_owned),
        base_repository: v.pointer("/base/repo/full_name").and_then(Value::as_str).map(str::to_owned),
        target: path(v, &["base", "ref"]),
        updated: s(v, "updated_at"),
    }
}

fn gh_issue(v: &Value) -> ForgeIssue {
    ForgeIssue {
        number: i(v, "number"),
        description: s(v, "body").chars().take(6_000).collect(),
        title: s(v, "title"),
        author: path(v, &["user", "login"]),
        state: s(v, "state"),
        url: s(v, "html_url"),
        comments: i(v, "comments"),
        updated: s(v, "updated_at"),
    }
}

// ---- GitLab ----

fn gl_state(raw: &str) -> String {
    match raw {
        "opened" => "open".into(),
        other => other.into(),
    }
}

fn gl_pull(v: &Value) -> ForgePull {
    ForgePull {
        number: i(v, "iid"),
        title: s(v, "title"),
        author: path(v, &["author", "username"]),
        state: gl_state(&s(v, "state")),
        draft: b(v, "draft"),
        url: s(v, "web_url"),
        source: s(v, "source_branch"),
        head_sha: None,
        base_sha: None,
        head_repository: None,
        base_repository: None,
        target: s(v, "target_branch"),
        updated: s(v, "updated_at"),
    }
}

fn gl_issue(v: &Value) -> ForgeIssue {
    ForgeIssue {
        number: i(v, "iid"),
        description: s(v, "description").chars().take(6_000).collect(),
        title: s(v, "title"),
        author: path(v, &["author", "username"]),
        state: gl_state(&s(v, "state")),
        url: s(v, "web_url"),
        comments: i(v, "user_notes_count"),
        updated: s(v, "updated_at"),
    }
}

// ---- Bitbucket ----

fn bb_state(raw: &str) -> String {
    match raw {
        "OPEN" => "open".into(),
        "MERGED" => "merged".into(),
        "DECLINED" => "declined".into(),
        "SUPERSEDED" => "closed".into(),
        "new" | "open" => "open".into(),
        "resolved" | "closed" => "closed".into(),
        other => other.to_lowercase(),
    }
}

pub(super) fn bb_pull(v: &Value) -> ForgePull {
    ForgePull {
        number: i(v, "id"),
        title: s(v, "title"),
        author: path(v, &["author", "display_name"]),
        state: bb_state(&s(v, "state")),
        draft: b(v, "draft"),
        url: path(v, &["links", "html", "href"]),
        source: path(v, &["source", "branch", "name"]),
        head_sha: v.pointer("/source/commit/hash").and_then(Value::as_str).map(str::to_owned),
        base_sha: v.pointer("/destination/commit/hash").and_then(Value::as_str).map(str::to_owned),
        head_repository: v.pointer("/source/repository/full_name").and_then(Value::as_str).map(str::to_owned),
        base_repository: v.pointer("/destination/repository/full_name").and_then(Value::as_str).map(str::to_owned),
        target: path(v, &["destination", "branch", "name"]),
        updated: s(v, "updated_on"),
    }
}

fn bb_issue(v: &Value) -> ForgeIssue {
    ForgeIssue {
        number: i(v, "id"),
        description: path(v, &["content", "raw"]).chars().take(6_000).collect(),
        title: s(v, "title"),
        author: path(v, &["reporter", "display_name"]),
        state: bb_state(&s(v, "state")),
        url: path(v, &["links", "html", "href"]),
        comments: 0,
        updated: s(v, "updated_on"),
    }
}

// ---- dispatch ----

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PullField {
    Reviewers,
    Assignees,
    Labels,
    Milestone,
}

#[derive(serde::Serialize)]
pub struct PullFieldOption {
    id: String,
    label: String,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullFields {
    reviewers: Vec<PullFieldOption>,
    reviewer_teams: Vec<PullFieldOption>,
    assignees: Vec<PullFieldOption>,
    labels: Vec<PullFieldOption>,
    milestone: Option<PullFieldOption>,
}

fn named_options(value: &Value, id_key: &str, label_key: &str) -> Vec<PullFieldOption> {
    value.as_array().into_iter().flatten().filter_map(|item| {
        let id = item.get(id_key)?.as_str()?.to_owned();
        if id.is_empty() { return None; }
        let label = item.get(label_key).and_then(Value::as_str).unwrap_or(&id).to_owned();
        Some(PullFieldOption { id, label })
    }).collect()
}

fn milestone_option(value: &Value) -> Option<PullFieldOption> {
    let title = value.get("title")?.as_str()?.to_owned();
    let number = value.get("number")?.as_i64()?;
    Some(PullFieldOption { id: number.to_string(), label: title })
}

fn pull_fields(value: &Value) -> PullFields {
    PullFields {
        reviewers: named_options(&value["requested_reviewers"], "login", "login"),
        reviewer_teams: named_options(&value["requested_teams"], "slug", "name"),
        assignees: named_options(&value["assignees"], "login", "login"),
        labels: named_options(&value["labels"], "name", "name"),
        milestone: milestone_option(&value["milestone"]),
    }
}

fn github_api(rr: &RepoRef) -> String {
    if rr.host == "github.com" {
        "https://api.github.com".to_owned()
    } else {
        format!("https://{}/api/v3", rr.host)
    }
}

fn github_base(rr: &RepoRef) -> AppResult<String> {
    if rr.provider != Provider::GitHub {
        return Err(AppError::Msg("Expected a GitHub repository".into()));
    }
    Ok(format!("{}/repos/{}/{}", github_api(rr), urlencode(&rr.owner), urlencode(&rr.repo)))
}

pub async fn verify_enterprise_token(rr: &RepoRef, token: &str) -> AppResult<()> {
    let url = format!("{}/user", github_api(rr));
    verify_github_user(&client(rr)?, url, token).await
}

async fn verify_github_user(client: &reqwest::Client, url: String, token: &str) -> AppResult<()> {
    let user = get_json(github_get(client, url, token)).await?;
    if user.get("login").and_then(Value::as_str).is_none() {
        return Err(AppError::Msg("The host did not return a GitHub user".into()));
    }
    Ok(())
}

fn github_get(c: &reqwest::Client, url: String, token: &str) -> RequestBuilder {
    c.get(url).bearer_auth(token).header("Accept", "application/vnd.github+json")
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostedCloneRepository {
    full_name: String,
    url: String,
}

pub fn github_clone_url(full_name: &str) -> Option<String> {
    let (owner, name) = full_name.split_once('/')?;
    (valid_clone_segment(owner) && valid_clone_segment(name))
        .then(|| format!("https://github.com/{full_name}.git"))
}

pub fn gitlab_clone_url(full_name: &str) -> Option<String> {
    (full_name.contains('/') && full_name.split('/').all(valid_clone_segment))
        .then(|| format!("https://gitlab.com/{full_name}.git"))
}

fn valid_clone_segment(part: &str) -> bool {
    !matches!(part, "" | "." | "..")
        && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn clone_list_client() -> AppResult<reqwest::Client> {
    crate::http::client_builder()
        .user_agent("GitMage")
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| AppError::Msg(format!("http: {error}")))
}

pub async fn github_clone_repositories(token: &str) -> AppResult<Vec<HostedCloneRepository>> {
    github_clone_repository_list(&clone_list_client()?, "https://api.github.com/user/repos?sort=full_name", token).await
}

pub async fn gitlab_clone_repositories(token: &str) -> AppResult<Vec<HostedCloneRepository>> {
    gitlab_clone_repository_list(&clone_list_client()?,
        "https://gitlab.com/api/v4/projects?membership=true&pagination=keyset&order_by=id&sort=asc", token).await
}

async fn github_clone_repository_list(
    client: &reqwest::Client, url: &str, token: &str,
) -> AppResult<Vec<HostedCloneRepository>> {
    github_pages(client, url, token).await?.into_iter().map(|record| {
        let full_name = s(&record, "full_name");
        let url = github_clone_url(&full_name)
            .ok_or_else(|| AppError::Msg("GitHub returned an invalid repository name".into()))?;
        Ok(HostedCloneRepository { full_name, url })
    }).collect()
}

async fn gitlab_clone_repository_list(
    client: &reqwest::Client, url: &str, token: &str,
) -> AppResult<Vec<HostedCloneRepository>> {
    let records = linked_pages(url, "GitLab", |page| client.get(page).bearer_auth(token)).await?;
    let mut repositories = records.into_iter().map(|record| {
        let full_name = s(&record, "path_with_namespace");
        let url = gitlab_clone_url(&full_name)
            .ok_or_else(|| AppError::Msg("GitLab returned an invalid project path".into()))?;
        Ok(HostedCloneRepository { full_name, url })
    }).collect::<AppResult<Vec<_>>>()?;
    repositories.sort_by(|left, right| left.full_name.cmp(&right.full_name));
    Ok(repositories)
}

async fn github_pages(c: &reqwest::Client, url: &str, token: &str) -> AppResult<Vec<Value>> {
    linked_pages(url, "GitHub", |page| github_get(c, page, token)).await
}

async fn linked_pages(
    url: &str, provider: &str, request: impl Fn(String) -> RequestBuilder,
) -> AppResult<Vec<Value>> {
    let mut page = reqwest::Url::parse(url).map_err(|_| AppError::Msg(format!("Invalid {provider} API URL")))?;
    let origin = page.origin();
    page.query_pairs_mut().append_pair("per_page", "100");
    let mut visited = std::collections::HashSet::new();
    let mut records = Vec::new();
    loop {
        if !visited.insert(page.clone()) {
            return Err(AppError::Msg(format!("{provider} returned a repeated page link")));
        }
        let response = request(page.to_string()).send().await
            .map_err(|error| AppError::Msg(format!("request: {error}")))?;
        let next = next_page_link(response.headers(), response.url(), provider);
        let json = decode_json(response).await?;
        let entries = match json {
            Value::Array(entries) => entries,
            _ => return Err(AppError::Msg(format!("Expected a list from {provider}"))),
        };
        records.extend(entries);
        let Some(next) = next? else { break };
        if next.origin() != origin || !next.username().is_empty() || next.password().is_some() {
            return Err(AppError::Msg(format!("{provider} returned a page link outside the API origin")));
        }
        page = next;
    }
    Ok(records)
}

fn next_page_link(
    headers: &reqwest::header::HeaderMap,
    current: &reqwest::Url,
    provider: &str,
) -> AppResult<Option<reqwest::Url>> {
    for header in headers.get_all(reqwest::header::LINK) {
        let value = header.to_str().map_err(|_| AppError::Msg(format!("Invalid {provider} Link header")))?;
        for link in value.split(',') {
            let Some((target, parameters)) = link.trim().strip_prefix('<').and_then(|part| part.split_once('>')) else {
                continue;
            };
            if parameters.split(';').any(|parameter| {
                parameter.trim().strip_prefix("rel=").is_some_and(|relation| {
                    relation.trim_matches('"').split_ascii_whitespace().any(|name| name == "next")
                })
            }) {
                let mut next = current.join(target).map_err(|_| AppError::Msg(format!("Invalid {provider} page link")))?;
                next.set_fragment(None);
                return Ok(Some(next));
            }
        }
    }
    Ok(None)
}

pub async fn fetch_pull_fields(rr: &RepoRef, token: &str, number: i64) -> AppResult<PullFields> {
    if number <= 0 {
        return Err(AppError::Msg("Expected a GitHub pull request number".into()));
    }
    let base = github_base(rr)?;
    let value = get_json(github_get(&client(rr)?, format!("{base}/pulls/{number}"), token)).await?;
    Ok(pull_fields(&value))
}

pub async fn fetch_pull_field_options(rr: &RepoRef, token: &str, field: PullField) -> AppResult<Vec<PullFieldOption>> {
    let base = github_base(rr)?;
    let endpoint = match field {
        PullField::Reviewers => "collaborators",
        PullField::Assignees => "assignees",
        PullField::Labels => "labels",
        PullField::Milestone => "milestones?state=open",
    };
    let records = github_pages(&client(rr)?, &format!("{base}/{endpoint}"), token).await?;
    Ok(match field {
        PullField::Reviewers | PullField::Assignees => named_options(&Value::Array(records), "login", "login"),
        PullField::Labels => named_options(&Value::Array(records), "name", "name"),
        PullField::Milestone => records.iter().filter_map(milestone_option).collect(),
    })
}

pub async fn change_pull_field(
    rr: &RepoRef, token: &str, number: i64, field: PullField, value: &str, add: bool,
) -> AppResult<()> {
    use reqwest::Method;
    use serde_json::json;

    if number <= 0 || value.is_empty() {
        return Err(AppError::Msg("Expected a pull request and field value".into()));
    }
    let base = github_base(rr)?;
    let method = if add { Method::POST } else { Method::DELETE };
    let issue = format!("{base}/issues/{number}");
    let c = client(rr)?;
    let request = match field {
        PullField::Reviewers => c.request(method, format!("{base}/pulls/{number}/requested_reviewers"))
            .json(&json!({ "reviewers": [value] })),
        PullField::Assignees => c.request(method, format!("{issue}/assignees"))
            .json(&json!({ "assignees": [value] })),
        PullField::Labels if add => c.post(format!("{issue}/labels"))
            .json(&json!({ "labels": [value] })),
        PullField::Labels => {
            let mut url = reqwest::Url::parse(&format!("{issue}/labels"))
                .map_err(|error| AppError::Msg(error.to_string()))?;
            url.path_segments_mut().map_err(|_| AppError::Msg("Invalid label URL".into()))?.push(value);
            c.delete(url)
        }
        PullField::Milestone => {
            let milestone = if add {
                Some(value.parse::<u64>().map_err(|_| AppError::Msg("Invalid milestone number".into()))?)
            } else {
                None
            };
            c.patch(issue).json(&json!({ "milestone": milestone }))
        }
    };
    let response = request.bearer_auth(token).header("Accept", "application/vnd.github+json")
        .send().await.map_err(|error| AppError::Msg(format!("request: {error}")))?;
    let status = response.status();
    if !status.is_success() {
        return Err(AppError::Msg(format!("GitHub could not update the pull request ({status})")));
    }
    Ok(())
}

/// Open pull/merge requests for the repo.
pub async fn fetch_pulls(rr: &RepoRef, token: &str) -> AppResult<Vec<ForgePull>> {
    let c = client(rr)?;
    let json = match rr.provider {
        Provider::GitHub => {
            let url = format!("{}/pulls?state=open", github_base(rr)?);
            return Ok(github_pages(&c, &url, token).await?.iter().map(gh_pull).collect());
        }
        Provider::GitLab => {
            let url = format!(
                "https://{}/api/v4/projects/{}/merge_requests?state=opened&per_page=50",
                rr.host,
                urlencode(&rr.full_path())
            );
            get_json(c.get(url).bearer_auth(token)).await?
        }
        Provider::Bitbucket => {
            let url = format!(
                "https://api.bitbucket.org/2.0/repositories/{}/pullrequests?state=OPEN&pagelen=50",
                rr.full_path()
            );
            get_json(c.get(url).bearer_auth(token)).await?
        }
    };
    let map = match rr.provider {
        Provider::GitHub => gh_pull,
        Provider::GitLab => gl_pull,
        Provider::Bitbucket => bb_pull,
    };
    Ok(list(&json).iter().map(map).collect())
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PullMergeMethod {
    Merge,
    Squash,
    Rebase,
}

#[derive(PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullMergeTarget {
    host: String,
    repository: String,
    base: String,
    base_sha: String,
    sha: String,
}

#[derive(serde::Serialize)]
pub struct PullMergeOptions {
    target: PullMergeTarget,
    methods: Vec<PullMergeMethod>,
}

fn allowed_merge_methods(repo: &Value) -> Vec<PullMergeMethod> {
    [
        ("allow_merge_commit", PullMergeMethod::Merge),
        ("allow_squash_merge", PullMergeMethod::Squash),
        ("allow_rebase_merge", PullMergeMethod::Rebase),
    ].into_iter().filter_map(|(key, method)| b(repo, key).then_some(method)).collect()
}

fn merge_target(pull: &Value, rr: &RepoRef) -> AppResult<PullMergeTarget> {
    let sha = path(pull, &["head", "sha"]);
    let base = path(pull, &["base", "ref"]);
    let base_sha = path(pull, &["base", "sha"]);
    let actual_repository = path(pull, &["base", "repo", "full_name"]);
    if s(pull, "state") != "open" || b(pull, "draft") {
        return Err(AppError::Msg("The pull request must be open and ready for review".into()));
    }
    if base.is_empty()
        || !actual_repository.eq_ignore_ascii_case(&rr.full_path())
        || [&sha, &base_sha].iter().any(|id| id.len() != 40 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err(AppError::Msg("GitHub did not return a valid pull request target".into()));
    }
    Ok(PullMergeTarget { host: rr.host.clone(), repository: actual_repository, base, base_sha, sha })
}

pub async fn fetch_pull_merge_options(rr: &RepoRef, token: &str, number: i64) -> AppResult<PullMergeOptions> {
    if number <= 0 {
        return Err(AppError::Msg("Expected a GitHub pull request number".into()));
    }
    let base = github_base(rr)?;
    let c = client(rr)?;
    let pull = get_json(github_get(&c, format!("{base}/pulls/{number}"), token)).await?;
    let target = merge_target(&pull, rr)?;
    let settings = get_json(github_get(&c, base, token)).await?;
    if settings.pointer("/permissions/push").and_then(Value::as_bool) == Some(false) {
        return Err(AppError::Msg("Merging on GitHub requires write access to this repository".into()));
    }
    let methods = allowed_merge_methods(&settings);
    if methods.is_empty() {
        if ["allow_merge_commit", "allow_squash_merge", "allow_rebase_merge"]
            .iter().all(|key| settings.get(key).and_then(Value::as_bool).is_none())
        {
            return Err(AppError::Msg("GitHub did not expose merge settings to this credential. Check its repository permissions".into()));
        }
        return Err(AppError::Msg("GitHub did not report any enabled merge methods for this repository".into()));
    }
    Ok(PullMergeOptions { target, methods })
}

pub async fn merge_pull(
    rr: &RepoRef,
    token: &str,
    number: i64,
    expected: PullMergeTarget,
    method: PullMergeMethod,
) -> AppResult<()> {
    if !expected.host.eq_ignore_ascii_case(&rr.host)
        || !expected.repository.eq_ignore_ascii_case(&rr.full_path())
    {
        return Err(AppError::Msg("The repository remote changed. Reopen the pull request".into()));
    }
    let options = fetch_pull_merge_options(rr, token, number).await?;
    let target = options.target;
    if target != expected {
        return Err(AppError::Msg("The pull request changed. Review it again before merging".into()));
    }
    if !options.methods.contains(&method) {
        return Err(AppError::Msg("The selected merge method is no longer enabled".into()));
    }
    let url = format!("{}/pulls/{number}/merge", github_base(rr)?);
    let response = client(rr)?.put(url).bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .json(&serde_json::json!({ "sha": target.sha, "merge_method": method }))
        .send().await.map_err(|error| AppError::Msg(format!("GitHub merge request: {error}")))?;
    let status = response.status();
    let result: Value = response.json().await
        .map_err(|error| AppError::Msg(format!("GitHub merge response ({status}): {error}")))?;
    if !status.is_success() || !b(&result, "merged") {
        return Err(AppError::Msg(format!("GitHub did not merge the pull request ({status}): {}", s(&result, "message"))));
    }
    Ok(())
}

/// GitHub's PR diff uses its merge base and also works for fork branches.
pub async fn fetch_pull_diff(rr: &RepoRef, token: &str, number: i64) -> AppResult<PullDiffSource> {
    if rr.provider != Provider::GitHub || number <= 0 {
        return Err(AppError::Msg("Expected a GitHub pull request number".into()));
    }
    let url = format!("{}/pulls/{number}", github_base(rr)?);
    github_pull_diff(&client(rr)?, &url, token, number).await
}

async fn github_pull_diff(client: &reqwest::Client, url: &str, token: &str, number: i64) -> AppResult<PullDiffSource> {
    let revision = github_pull_diff_revision(client, url, token, number).await?;
    let response = client.get(url)
        .bearer_auth(token)
        .header("Accept", "application/vnd.github.diff")
        .send().await
        .map_err(|e| AppError::Msg(format!("request: {e}")))?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_ACCEPTABLE {
        return Ok(PullDiffSource::Git(revision));
    }
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(AppError::ForgeUnauthorized);
    }
    if !status.is_success() {
        return Err(AppError::Msg(format!("Could not load pull request diff ({status})")));
    }
    let text = response.text().await.map_err(|error| AppError::Msg(format!("read: {error}")))?;
    let latest = github_pull_diff_revision(client, url, token, number).await?;
    if !revision.matches(&latest) {
        return Err(AppError::Msg("The pull request changed while loading its diff. Reopen it to review the latest revision".into()));
    }
    Ok(PullDiffSource::GitHub(PullDiff { text, pull: latest.pull }))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullDiff {
    pub text: String,
    pub pull: ForgePull,
}

pub enum PullDiffSource {
    GitHub(PullDiff),
    Git(PullDiffRevision),
}

pub struct PullDiffRevision {
    pub base: String,
    pub head: String,
    pub pull: ForgePull,
}

impl PullDiffRevision {
    fn matches(&self, other: &Self) -> bool {
        self.base == other.base && self.head == other.head
            && self.pull.target == other.pull.target && self.pull.source == other.pull.source
            && self.pull.base_repository == other.pull.base_repository
            && self.pull.head_repository == other.pull.head_repository
    }
}

async fn github_pull_diff_revision(client: &reqwest::Client, url: &str, token: &str, number: i64) -> AppResult<PullDiffRevision> {
    let result = get_json(github_get(client, url.to_owned(), token)).await?;
    let base = result.pointer("/base/sha").and_then(Value::as_str);
    let head = result.pointer("/head/sha").and_then(Value::as_str);
    match (base, head) {
        (Some(base), Some(head)) if i(&result, "number") == number =>
            Ok(PullDiffRevision { base: base.into(), head: head.into(), pull: gh_pull(&result) }),
        _ => Err(AppError::Msg("GitHub did not return both pull request commits".into())),
    }
}

/// Open issues for the repo.
pub async fn fetch_issues(rr: &RepoRef, token: &str) -> AppResult<Vec<ForgeIssue>> {
    let c = client(rr)?;
    match rr.provider {
        Provider::GitHub => {
            let url = format!("{}/issues?state=open&per_page=50", github_base(rr)?);
            let json = get_json(c.get(url).bearer_auth(token).header("Accept", "application/vnd.github+json")).await?;
            // GitHub's issues endpoint includes PRs; drop those.
            Ok(list(&json)
                .iter()
                .filter(|v| v.get("pull_request").is_none())
                .map(gh_issue)
                .collect())
        }
        Provider::GitLab => {
            let url = format!(
                "https://{}/api/v4/projects/{}/issues?state=opened&per_page=50",
                rr.host,
                urlencode(&rr.full_path())
            );
            let json = get_json(c.get(url).bearer_auth(token)).await?;
            Ok(list(&json).iter().map(gl_issue).collect())
        }
        Provider::Bitbucket => {
            let url = format!(
                "https://api.bitbucket.org/2.0/repositories/{}/issues?pagelen=50",
                rr.full_path()
            );
            let json = get_json(c.get(url).bearer_auth(token)).await?;
            Ok(list(&json).iter().map(bb_issue).collect())
        }
    }
}

/// Minimal percent-encoding for a GitLab project path ("/" → "%2F").
fn urlencode(s: &str) -> String {
    s.replace('/', "%2F")
}

// ---- create pull/merge request ----

/// Endpoint + JSON body for creating a PR/MR — pure so it's unit-testable.
pub struct PullSpec {
    pub url: String,
    pub body: Value,
}

/// Build the create-PR request for `rr` (source → target branch).
pub fn pull_request_spec(
    rr: &RepoRef,
    title: &str,
    body: &str,
    source: &str,
    target: &str,
) -> PullSpec {
    match rr.provider {
        Provider::GitHub => PullSpec {
            url: format!("{}/repos/{}/{}/pulls", github_api(rr), urlencode(&rr.owner), urlencode(&rr.repo)),
            body: serde_json::json!({ "title": title, "head": source, "base": target, "body": body }),
        },
        Provider::GitLab => PullSpec {
            url: format!(
                "https://{}/api/v4/projects/{}/merge_requests",
                rr.host,
                urlencode(&rr.full_path())
            ),
            body: serde_json::json!({
                "source_branch": source, "target_branch": target,
                "title": title, "description": body
            }),
        },
        Provider::Bitbucket => PullSpec {
            url: format!(
                "https://api.bitbucket.org/2.0/repositories/{}/pullrequests",
                rr.full_path()
            ),
            body: serde_json::json!({
                "title": title, "description": body,
                "source": { "branch": { "name": source } },
                "destination": { "branch": { "name": target } }
            }),
        },
    }
}

/// Web URL of the created PR from the provider's JSON response.
fn created_pull_url(provider: Provider, v: &Value) -> String {
    match provider {
        Provider::GitHub => s(v, "html_url"),
        Provider::GitLab => s(v, "web_url"),
        Provider::Bitbucket => path(v, &["links", "html", "href"]),
    }
}

/// Create a PR/MR and return its web URL.
pub async fn create_pull(
    rr: &RepoRef,
    token: &str,
    title: &str,
    body: &str,
    source: &str,
    target: &str,
) -> AppResult<String> {
    let c = client(rr)?;
    let spec = pull_request_spec(rr, title, body, source, target);
    submit_pull_request(&c, rr.provider, token, spec).await
}

async fn submit_pull_request(
    client: &reqwest::Client, provider: Provider, token: &str, spec: PullSpec,
) -> AppResult<String> {
    let mut req = client.post(&spec.url).bearer_auth(token).json(&spec.body);
    if provider == Provider::GitHub {
        req = req.header("Accept", "application/vnd.github+json");
    }
    // get_json accepts any 2xx (POST create returns 201).
    let json = get_json(req).await?;
    Ok(created_pull_url(provider, &json))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn submits_authenticated_pull_requests_to_simulated_providers() {
        use std::{io::{BufRead, BufReader, Read, Write}, net::TcpListener, time::Duration};

        let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5))
            .build().unwrap();
        let web_url = "https://forge.example.test/review/42";
        for (provider, response) in [
            (Provider::GitHub, json!({"html_url": web_url})),
            (Provider::GitLab, json!({"web_url": web_url})),
            (Provider::Bitbucket, json!({"links": {"html": {"href": web_url}}})),
        ] {
            let mut repo = rr(provider);
            if provider == Provider::GitHub {
                repo.host = "forge.example.test".into();
            }
            let mut spec = pull_request_spec(&repo, "Review me", "Details", "topic", "main");
            let resource = reqwest::Url::parse(&spec.url).unwrap().path().to_owned();
            let expected = spec.body.clone();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            spec.url = format!("http://{}{resource}", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut reader = BufReader::new(&mut socket);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert_eq!(line.trim(), format!("POST {resource} HTTP/1.1"));
                let headers: std::collections::HashMap<_, _> = reader.by_ref().lines()
                    .map(Result::unwrap).take_while(|line| !line.is_empty())
                    .map(|line| {
                        let (key, value) = line.split_once(':').unwrap();
                        (key.to_ascii_lowercase(), value.trim().to_owned())
                    }).collect();
                assert_eq!(headers["authorization"], "Bearer fixture");
                assert_eq!(headers["content-type"], "application/json");
                let mut payload = vec![0; headers["content-length"].parse().unwrap()];
                reader.read_exact(&mut payload).unwrap();
                assert_eq!(serde_json::from_slice::<Value>(&payload).unwrap(), expected);
                let body = response.to_string();
                write!(socket, "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            });
            let result = tauri::async_runtime::block_on(submit_pull_request(
                &client, provider, "fixture", spec,
            ));
            server.join().unwrap();
            assert_eq!(result.unwrap(), web_url);
        }
    }

    #[test]
    #[ignore = "requires network access and a GitHub read token"]
    fn github_reads_live_pull_requests_and_diffs() {
        let token = std::env::var("GITMAGE_TEST_GITHUB_TOKEN").expect("GitHub read token");
        let repo = RepoRef {
            provider: Provider::GitHub,
            host: "github.com".into(),
            owner: "git".into(),
            repo: "git".into(),
        };
        tauri::async_runtime::block_on(async {
            let pulls = fetch_pulls(&repo, &token).await.unwrap();
            let pull = pulls.iter().find(|pull| !pull.draft).expect("public repository has an open reviewable pull request");
            let diff = fetch_pull_diff(&repo, &token, pull.number).await.unwrap();
            let error = fetch_pull_merge_options(&repo, &token, pull.number).await
                .err().expect("the fixture repository does not grant this account write access");
            assert!(error.to_string().contains("requires write access"));
            let reviewed_number = match diff {
                PullDiffSource::GitHub(diff) => diff.pull.number,
                PullDiffSource::Git(revision) => revision.pull.number,
            };
            assert_eq!(reviewed_number, pull.number);
            let _ = github_clone_repositories(&token).await.unwrap();
        });
    }

    #[test]
    fn enterprise_checks_the_user_endpoint_with_authentication_on_the_first_request() {
        use std::{io::{BufRead, BufReader, Write}, net::TcpListener, time::Duration};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let url = format!("http://{address}/api/v3");
        let server = std::thread::spawn(move || {
            for (resource, response) in [
                ("/api/v3/user", r#"{"login":"fixture"}"#),
                ("/api/v3/repos/org/repo/pulls?state=open&per_page=100",
                    r#"[{"number":42,"title":"Fixture pull","state":"open"}]"#),
            ] {
                let (mut socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut reader = BufReader::new(&socket);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert_eq!(line.trim(), format!("GET {resource} HTTP/1.1"));
                let mut authorized = false;
                for line in reader.lines().map(Result::unwrap).take_while(|line| !line.is_empty()) {
                    authorized |= line.eq_ignore_ascii_case("authorization: bearer test-enterprise-token");
                }
                let (status, body) = if authorized { ("200 OK", response) }
                    else { ("401 Unauthorized", r#"{"message":"Authorization required"}"#) };
                write!(socket, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap();
        tauri::async_runtime::block_on(async {
            verify_github_user(&client, format!("{url}/user"), "test-enterprise-token").await.unwrap();
            let pulls = github_pages(&client, &format!("{url}/repos/org/repo/pulls?state=open"),
                "test-enterprise-token").await.unwrap();
            assert_eq!(pulls.len(), 1);
            assert_eq!(gh_pull(&pulls[0]).number, 42);
        });
        server.join().unwrap();

        let repo = RepoRef {
            provider: Provider::GitHub, host: "git.example.test:8443".into(), owner: "org".into(), repo: "repo".into(),
        };
        assert_eq!(github_api(&repo), "https://git.example.test:8443/api/v3");
    }

    #[test]
    fn github_rejects_a_diff_loaded_across_a_base_revision_change() {
        use std::{io::{BufRead, BufReader, Write}, net::TcpListener, time::Duration};
        for latest_base in ["original-base", "updated-base"] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let revision = |base| json!({
                    "number": 42,
                    "base": { "sha": base, "ref": "main", "repo": { "full_name": "owner/repo" } },
                    "head": { "sha": "unchanged-head", "ref": "topic", "repo": { "full_name": "fork/repo" } },
                }).to_string();
                for (accept, body) in [
                    ("application/vnd.github+json", revision("original-base")),
                    ("application/vnd.github.diff", "+reviewed change".into()),
                    ("application/vnd.github+json", revision(latest_base)),
                ] {
                    let (mut stream, _) = listener.accept().unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                    let mut reader = BufReader::new(&mut stream);
                    let mut request = String::new();
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break }
                        request.push_str(&line);
                    }
                    assert!(request.starts_with("GET /pulls/42 HTTP/1.1"));
                    assert!(request.to_ascii_lowercase().contains(&format!("accept: {accept}\r\n")));
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                }
            });
            let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(3)).build().unwrap();
            let url = format!("http://{address}/pulls/42");
            let result = tauri::async_runtime::block_on(github_pull_diff(&client, &url, "fixture", 42));
            if latest_base == "original-base" {
                let Ok(PullDiffSource::GitHub(diff)) = result else { panic!("Expected a verified diff") };
                assert_eq!(diff.text, "+reviewed change");
                assert_eq!(diff.pull.head_sha.as_deref(), Some("unchanged-head"));
            } else {
                assert!(matches!(result, Err(error) if error.to_string().contains("changed while loading")));
            }
            server.join().unwrap();
        }
    }

    #[test]
    fn github_clone_list_accepts_empty_accounts_and_builds_canonical_urls() {
        use std::{io::{BufRead, BufReader, Write}, net::TcpListener, time::Duration};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/user/repos", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for body in ["[]", r#"[{"full_name":"team/private.repo","clone_url":"https://other.invalid/repo.git"}]"#] {
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut line = String::new();
                let mut authenticated = false;
                loop {
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break }
                    authenticated |= line.trim().eq_ignore_ascii_case("authorization: Bearer fixture");
                    line.clear();
                }
                assert!(authenticated);
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(3)).build().unwrap();
        let get = || tauri::async_runtime::block_on(github_clone_repository_list(&client, &url, "fixture")).unwrap();
        assert!(get().is_empty());
        let repositories = get();
        assert_eq!(repositories[0].url, "https://github.com/team/private.repo.git");
        assert!(github_clone_url("team/../other").is_none());
        assert!(github_clone_url("team/repo?").is_none());
        server.join().unwrap();
    }

    #[test]
    fn gitlab_clone_list_follows_keyset_links_and_keeps_subgroups() {
        use std::{io::{BufRead, BufReader, Write}, net::TcpListener, time::Duration};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/projects?membership=true&pagination=keyset&order_by=id&sort=asc",
            listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for (resource, link, body) in [
                ("/projects?membership=true&pagination=keyset&order_by=id&sort=asc&per_page=100",
                    "Link: </projects?id_after=10>; rel=\"next\"\r\n",
                    r#"[{"path_with_namespace":"team/subgroup/private","http_url_to_repo":"https://other.invalid/repo.git"}]"#),
                ("/projects?id_after=10", "", "[]"),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert_eq!(line.trim(), format!("GET {resource} HTTP/1.1"));
                let mut authenticated = false;
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break }
                    authenticated |= line.trim().eq_ignore_ascii_case("authorization: Bearer fixture");
                }
                assert!(authenticated);
                write!(stream, "HTTP/1.1 200 OK\r\n{link}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(3)).build().unwrap();
        let repositories = tauri::async_runtime::block_on(gitlab_clone_repository_list(&client, &url, "fixture")).unwrap();
        assert_eq!(repositories.len(), 1);
        assert_eq!(repositories[0].url, "https://gitlab.com/team/subgroup/private.git");
        assert!(gitlab_clone_url("team/../other").is_none());
        assert!(gitlab_clone_url("team/repo?").is_none());
        server.join().unwrap();
    }

    #[test]
    fn github_pagination_follows_the_next_link_even_after_a_short_page() {
        use std::{io::{BufRead, BufReader, Write}, net::TcpListener, time::Duration};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for (resource, link, body) in [
                ("/repos/owner/repo/labels?per_page=100", "Link: </repositories/42/labels?cursor=more>; rel=\"next\"\r\n", r#"[{"name":"first"}]"#),
                ("/repositories/42/labels?cursor=more", "", r#"[{"name":"second"}]"#),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert_eq!(line.trim(), format!("GET {resource} HTTP/1.1"));
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break }
                }
                write!(stream, "HTTP/1.1 200 OK\r\n{link}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(3)).build().unwrap();
        let url = format!("http://{address}/repos/owner/repo/labels");
        let values = tauri::async_runtime::block_on(github_pages(&client, &url, "fixture")).unwrap();
        assert_eq!(values, vec![json!({"name":"first"}), json!({"name":"second"})]);
        server.join().unwrap();
    }

    #[test]
    fn github_squash_only_repository_settings_are_respected() {
        let options = allowed_merge_methods(&json!({
            "allow_merge_commit": false,
            "allow_squash_merge": true,
            "allow_rebase_merge": false,
        }));
        assert!(options == [PullMergeMethod::Squash]);
    }

    #[test]
    fn github_merge_rejects_a_different_host_before_contacting_the_remote() {
        let repository = RepoRef {
            provider: Provider::GitHub,
            host: "github.enterprise.test".into(),
            owner: "owner".into(),
            repo: "repo".into(),
        };
        let confirmation = PullMergeTarget {
            host: "github.com".into(),
            repository: "owner/repo".into(),
            base: "main".into(),
            base_sha: "b".repeat(40),
            sha: "a".repeat(40),
        };
        let result = tauri::async_runtime::block_on(
            merge_pull(&repository, "fixture", 42, confirmation, PullMergeMethod::Squash),
        );
        assert!(result.unwrap_err().to_string().contains("repository remote changed"));
    }

    #[test]
    fn maps_github_pull_and_marks_merged() {
        let open = json!({
            "number": 7, "title": "Add feature", "state": "open", "draft": true,
            "html_url": "https://github.com/o/r/pull/7", "updated_at": "2026-01-02T03:04:05Z",
            "user": {"login": "alice"}, "head": {"ref": "feat"}, "base": {"ref": "main"},
            "merged_at": null
        });
        let p = gh_pull(&open);
        assert_eq!(p.number, 7);
        assert_eq!(p.author, "alice");
        assert_eq!(p.state, "open");
        assert!(p.draft);
        assert_eq!(p.source, "feat");
        assert_eq!(p.target, "main");

        let merged = json!({"number": 8, "state": "closed", "merged_at": "2026-01-03T00:00:00Z"});
        assert_eq!(gh_pull(&merged).state, "merged");
    }

    #[test]
    fn github_issues_exclude_prs() {
        let payload = json!([
            {"number": 1, "title": "bug", "user": {"login": "bob"}, "state": "open", "comments": 2},
            {"number": 2, "title": "a pr", "user": {"login": "x"}, "pull_request": {"url": "..."}}
        ]);
        let issues: Vec<_> = list(&payload)
            .iter()
            .filter(|v| v.get("pull_request").is_none())
            .map(gh_issue)
            .collect();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].number, 1);
        assert_eq!(issues[0].comments, 2);
    }

    #[test]
    fn maps_gitlab_mr_state_and_iid() {
        let v = json!({
            "iid": 12, "title": "MR", "state": "opened", "draft": false,
            "web_url": "https://gitlab.com/g/p/-/merge_requests/12",
            "author": {"username": "carol"}, "source_branch": "x", "target_branch": "main",
            "updated_at": "2026-01-01T00:00:00Z"
        });
        let p = gl_pull(&v);
        assert_eq!(p.number, 12);
        assert_eq!(p.state, "open", "opened normalised to open");
        assert_eq!(p.author, "carol");
    }

    #[test]
    fn maps_bitbucket_pull_nested_links() {
        let v = json!({
            "id": 3, "title": "BB PR", "state": "MERGED",
            "author": {"display_name": "Dave"},
            "links": {"html": {"href": "https://bitbucket.org/w/r/pull-requests/3"}},
            "source": {"branch": {"name": "feature"}},
            "destination": {"branch": {"name": "develop"}},
            "updated_on": "2026-01-04T00:00:00Z"
        });
        let p = bb_pull(&v);
        assert_eq!(p.number, 3);
        assert_eq!(p.state, "merged");
        assert_eq!(p.author, "Dave");
        assert_eq!(p.url, "https://bitbucket.org/w/r/pull-requests/3");
        assert_eq!(p.source, "feature");
        assert_eq!(p.target, "develop");
    }

    #[test]
    fn list_handles_values_wrapper_and_bare_array() {
        assert_eq!(list(&json!({"values": [1, 2, 3]})).len(), 3);
        assert_eq!(list(&json!([1, 2])).len(), 2);
        assert_eq!(list(&json!({})).len(), 0);
    }

    #[test]
    fn gitlab_path_is_percent_encoded() {
        assert_eq!(urlencode("group/sub/project"), "group%2Fsub%2Fproject");
    }

    fn rr(provider: Provider) -> RepoRef {
        RepoRef {
            provider,
            host: match provider {
                Provider::GitHub => "github.com",
                Provider::GitLab => "gitlab.com",
                Provider::Bitbucket => "bitbucket.org",
            }.into(),
            owner: "grp".into(),
            repo: "proj".into(),
        }
    }

    #[test]
    fn uses_enterprise_rest_root_and_sends_credentials_on_the_first_request() {
        let mut repo = rr(Provider::GitHub);
        repo.host = "git.example.test:8443".into();
        let base = github_base(&repo).unwrap();
        assert_eq!(base, "https://git.example.test:8443/api/v3/repos/grp/proj");
        let request = github_get(&client(&repo).unwrap(), format!("{}/user", github_api(&repo)), "test")
            .build().unwrap();
        assert_eq!(request.url().as_str(), "https://git.example.test:8443/api/v3/user");
        assert_eq!(request.headers()["authorization"], "Bearer test");
        assert_eq!(pull_request_spec(&repo, "T", "B", "feat", "main").url, format!("{base}/pulls"));
    }

    #[test]
    fn github_pull_spec_uses_head_base() {
        let spec = pull_request_spec(&rr(Provider::GitHub), "T", "B", "feat", "main");
        assert_eq!(spec.url, "https://api.github.com/repos/grp/proj/pulls");
        assert_eq!(spec.body["head"], "feat");
        assert_eq!(spec.body["base"], "main");
        assert_eq!(spec.body["title"], "T");
    }

    #[test]
    fn gitlab_mr_spec_encodes_path_and_uses_branch_fields() {
        let spec = pull_request_spec(&rr(Provider::GitLab), "T", "B", "feat", "main");
        assert_eq!(spec.url, "https://gitlab.com/api/v4/projects/grp%2Fproj/merge_requests");
        assert_eq!(spec.body["source_branch"], "feat");
        assert_eq!(spec.body["target_branch"], "main");
    }

    #[test]
    fn bitbucket_pr_spec_nests_branches() {
        let spec = pull_request_spec(&rr(Provider::Bitbucket), "T", "B", "feat", "main");
        assert!(spec.url.ends_with("/repositories/grp/proj/pullrequests"));
        assert_eq!(spec.body["source"]["branch"]["name"], "feat");
        assert_eq!(spec.body["destination"]["branch"]["name"], "main");
    }

    #[test]
    fn created_pull_url_per_provider() {
        assert_eq!(
            created_pull_url(Provider::GitHub, &json!({"html_url": "https://gh/pr/1"})),
            "https://gh/pr/1"
        );
        assert_eq!(
            created_pull_url(Provider::GitLab, &json!({"web_url": "https://gl/mr/1"})),
            "https://gl/mr/1"
        );
        assert_eq!(
            created_pull_url(
                Provider::Bitbucket,
                &json!({"links": {"html": {"href": "https://bb/pr/1"}}})
            ),
            "https://bb/pr/1"
        );
    }
}
