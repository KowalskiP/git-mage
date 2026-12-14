use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{AppError, AppResult};

use super::{api_url, get, get_response, git_url, guid};

const PAGE_SIZE: u32 = 50;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PullStatus {
    Active,
    Completed,
    Abandoned,
    All,
}

impl PullStatus {
    fn value(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Completed => "completed",
            Self::Abandoned => "abandoned",
            Self::All => "all",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequest {
    pull_request_id: u32,
    title: String,
    status: String,
    #[serde(default)]
    is_draft: bool,
    source_ref_name: String,
    target_ref_name: String,
    created_by: Identity,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Identity {
    display_name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullPage {
    pulls: Vec<PullRequest>,
    next_skip: Option<u32>,
}

fn pull_url(organization: &str, repository: &str, tail: &[&str]) -> AppResult<Url> {
    if !guid(repository) {
        return Err(AppError::Msg(
            "Expected an Azure Repos repository ID".into(),
        ));
    }
    let mut path = vec!["_apis", "git", "repositories", repository, "pullrequests"];
    path.extend(tail);
    api_url(organization, &path)
}

fn decode_page(value: Value, skip: u32) -> AppResult<PullPage> {
    let pulls: Vec<PullRequest> = serde_json::from_value(value["value"].clone())
        .map_err(|_| AppError::Msg("Azure DevOps did not return a pull request list".into()))?;
    let next_skip = if pulls.len() == PAGE_SIZE as usize {
        skip.checked_add(PAGE_SIZE)
    } else {
        None
    };
    Ok(PullPage { pulls, next_skip })
}

pub async fn list(
    organization: &str,
    repository: &str,
    status: PullStatus,
    skip: u32,
) -> AppResult<PullPage> {
    let mut url = pull_url(organization, repository, &[])?;
    url.query_pairs_mut()
        .append_pair("searchCriteria.status", status.value())
        .append_pair("$top", &PAGE_SIZE.to_string())
        .append_pair("$skip", &skip.to_string());
    decode_page(get(url).await?, skip)
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    change_type: String,
    original_path: Option<String>,
    item: Item,
}

#[derive(Deserialize, Serialize)]
struct Item {
    path: String,
}

#[derive(Deserialize)]
struct Iteration {
    id: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangePage {
    change_entries: Vec<FileChange>,
    #[serde(default)]
    next_skip: u32,
    #[serde(default)]
    next_top: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullDetails {
    description: String,
    web_url: String,
    iteration: u32,
    files: Vec<FileChange>,
}

fn browser_url(organization: &str, remote: &str, number: u32) -> AppResult<String> {
    let mut url = git_url(remote)
        .filter(|url| {
            url.path_segments().and_then(|mut segments| segments.next()) == Some(organization)
        })
        .ok_or_else(|| {
            AppError::Msg("Azure DevOps returned an invalid pull request repository URL".into())
        })?;
    url.path_segments_mut()
        .expect("validated HTTPS URL")
        .extend(["pullrequest", &number.to_string()]);
    Ok(url.into())
}

async fn pull_record(organization: &str, repository: &str, number: u32) -> AppResult<Value> {
    if number == 0 {
        return Err(AppError::Msg(
            "Expected an Azure DevOps pull request number".into(),
        ));
    }
    let number_text = number.to_string();
    let pull = get(pull_url(organization, repository, &[&number_text])?).await?;
    if pull["pullRequestId"].as_u64() != Some(u64::from(number))
        || !pull["repository"]["id"]
            .as_str()
            .is_some_and(|id| id.eq_ignore_ascii_case(repository))
    {
        return Err(AppError::Msg(
            "Azure DevOps returned a different pull request".into(),
        ));
    }
    Ok(pull)
}

pub async fn details(organization: &str, repository: &str, number: u32) -> AppResult<PullDetails> {
    let pull = pull_record(organization, repository, number).await?;
    let number_text = number.to_string();
    let remote = pull["repository"]["remoteUrl"].as_str().unwrap_or_default();
    let web_url = browser_url(organization, remote, number)?;
    let description = pull["description"].as_str().unwrap_or_default().to_owned();

    let iterations = get(pull_url(
        organization,
        repository,
        &[&number_text, "iterations"],
    )?)
    .await?;
    let iterations: Vec<Iteration> =
        serde_json::from_value(iterations["value"].clone()).map_err(|_| {
            AppError::Msg("Azure DevOps did not return the pull request iterations".into())
        })?;
    let iteration = iterations
        .into_iter()
        .map(|value| value.id)
        .max()
        .filter(|id| *id != 0)
        .ok_or_else(|| {
            AppError::Msg("Azure DevOps did not return a comparison for this pull request".into())
        })?;
    let iteration_text = iteration.to_string();
    let endpoint = pull_url(
        organization,
        repository,
        &[&number_text, "iterations", &iteration_text, "changes"],
    )?;

    let mut files = Vec::new();
    let (mut skip, mut top) = (0, 1000);
    loop {
        let mut url = endpoint.clone();
        url.query_pairs_mut()
            .append_pair("$compareTo", "0")
            .append_pair("$skip", &skip.to_string())
            .append_pair("$top", &top.to_string());
        let reply = get(url).await?;
        let page: ChangePage = serde_json::from_value(reply).map_err(|_| {
            AppError::Msg("Azure DevOps did not return the pull request changes".into())
        })?;
        files.extend(page.change_entries);
        if page.next_skip == 0 && page.next_top == 0 {
            break;
        }
        if page.next_skip <= skip || !(1..=2000).contains(&page.next_top) {
            return Err(AppError::Msg(
                "Azure DevOps returned an invalid continuation for pull request changes".into(),
            ));
        }
        (skip, top) = (page.next_skip, page.next_top);
    }
    Ok(PullDetails {
        description,
        web_url,
        iteration,
        files,
    })
}

const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Serialize)]
pub struct FileDiff {
    text: String,
    binary: bool,
}

impl FileChange {
    fn paths(&self) -> (Option<&str>, Option<&str>) {
        let has = |kind: &str| {
            self.change_type
                .split(',')
                .any(|value| value.trim().eq_ignore_ascii_case(kind))
        };
        let before = self
            .original_path
            .as_deref()
            .filter(|path| !path.is_empty())
            .unwrap_or(&self.item.path);
        (
            if has("add") { None } else { Some(before) },
            if has("delete") {
                None
            } else {
                Some(&self.item.path)
            },
        )
    }
}

fn item_url(organization: &str, repository: &str, commit: &str, path: &str) -> AppResult<Url> {
    if !guid(repository)
        || commit.len() != 40
        || !commit.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(AppError::Msg(
            "Expected an Azure Repos repository and immutable commit ID".into(),
        ));
    }
    if !path.starts_with('/') || path.starts_with("//") || path.len() > 4096 || path.contains('\0')
    {
        return Err(AppError::Msg(
            "Expected a file path in the Azure Repos repository".into(),
        ));
    }
    let mut url = api_url(
        organization,
        &["_apis", "git", "repositories", repository, "items"],
    )?;
    url.query_pairs_mut()
        .append_pair("path", path)
        .append_pair("versionDescriptor.version", commit)
        .append_pair("versionDescriptor.versionType", "commit")
        .append_pair("download", "true");
    Ok(url)
}

async fn item_bytes(
    organization: &str,
    repository: &str,
    commit: &str,
    path: Option<&str>,
) -> AppResult<Option<Vec<u8>>> {
    let Some(path) = path else {
        return Ok(None);
    };
    let url = item_url(organization, repository, commit, path)?;
    let mut reply = get_response(url, "application/octet-stream").await?;
    if !reply.status().is_success() {
        return Err(AppError::Msg(format!(
            "Azure DevOps could not load {path} (HTTP {})",
            reply.status()
        )));
    }
    let too_large = || {
        AppError::Msg(format!(
            "The file exceeds the 2 MiB diff preview limit: {path}"
        ))
    };
    if reply
        .content_length()
        .is_some_and(|length| length > MAX_FILE_BYTES as u64)
    {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = reply
        .chunk()
        .await
        .map_err(|error| AppError::Msg(format!("Azure file download: {error}")))?
    {
        if chunk.len() > MAX_FILE_BYTES - bytes.len() {
            return Err(too_large());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(Some(bytes))
}

fn render_file_diff(
    change: &FileChange,
    before: Option<&[u8]>,
    after: Option<&[u8]>,
) -> AppResult<FileDiff> {
    let left = before.unwrap_or_default();
    let right = after.unwrap_or_default();
    let binary = [left, right]
        .into_iter()
        .any(|side| side.contains(&0) || std::str::from_utf8(side).is_err());
    if binary || left == right {
        return Ok(FileDiff {
            text: String::new(),
            binary,
        });
    }

    let directory = tempfile::tempdir()?;
    std::fs::write(directory.path().join("before"), left)?;
    std::fs::write(directory.path().join("after"), right)?;
    let output = crate::git::cmd::git_command()
        .current_dir(directory.path())
        .args([
            "diff",
            "--no-index",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--",
            "before",
            "after",
        ])
        .output()?;
    if output.status.code() != Some(1) {
        return Err(AppError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    let patch = String::from_utf8(output.stdout)
        .map_err(|_| AppError::Msg("Git did not return a UTF-8 diff".into()))?;
    let Some((_, hunks)) = patch.split_once("\n@@ ") else {
        return Err(AppError::Msg(
            "Git did not return any text diff hunks".into(),
        ));
    };
    let (old_path, new_path) = change.paths();
    let label = |prefix: &str, path: Option<&str>| {
        path.map_or_else(
            || "/dev/null".into(),
            |path| format!("{prefix}{}", path.escape_debug()),
        )
    };
    let text = format!(
        "--- {}\n+++ {}\n@@ {hunks}",
        label("a", old_path),
        label("b", new_path)
    );
    Ok(FileDiff {
        text,
        binary: false,
    })
}

pub async fn file_diff(
    organization: &str,
    repository: &str,
    number: u32,
    iteration: u32,
    change: FileChange,
) -> AppResult<FileDiff> {
    if iteration == 0 {
        return Err(AppError::Msg("Expected a pull request iteration ID".into()));
    }
    let pull = pull_record(organization, repository, number).await?;
    let source_repository = pull
        .pointer("/forkSource/repository/id")
        .and_then(Value::as_str)
        .unwrap_or(repository);
    let response = get(pull_url(
        organization,
        repository,
        &[&number.to_string(), "iterations", &iteration.to_string()],
    )?)
    .await?;
    if response["id"].as_u64() != Some(u64::from(iteration)) {
        return Err(AppError::Msg(
            "Azure DevOps returned a different pull request iteration".into(),
        ));
    }
    let base = response
        .pointer("/commonRefCommit/commitId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let head = response
        .pointer("/sourceRefCommit/commitId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let (old_path, new_path) = change.paths();
    let before = item_bytes(organization, repository, base, old_path).await?;
    let after = item_bytes(organization, source_repository, head, new_path).await?;
    tauri::async_runtime::spawn_blocking(move || {
        render_file_diff(&change, before.as_deref(), after.as_deref())
    })
    .await
    .map_err(|error| AppError::Msg(format!("Azure DevOps diff task: {error}")))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn file_diff_uses_original_paths_and_distinguishes_binary_files() {
        let change: FileChange = serde_json::from_value(json!({
            "changeType": "rename, edit",
            "originalPath": "/original name.ts",
            "item": {"path": "/new name.ts"}
        }))
        .unwrap();
        let diff = render_file_diff(&change, Some(b"keep\nold\n"), Some(b"keep\nnew\n")).unwrap();
        assert!(diff
            .text
            .starts_with("--- a/original name.ts\n+++ b/new name.ts\n@@ "));
        assert!(diff.text.contains("-old\n+new\n"));
        assert!(!diff.binary);

        assert!(
            render_file_diff(&change, Some(b"a\0"), Some(b"b\0"))
                .unwrap()
                .binary
        );
        assert!(
            render_file_diff(&change, Some(b"unchanged"), Some(b"unchanged"))
                .unwrap()
                .text
                .is_empty()
        );

        let added: FileChange = serde_json::from_value(json!({
            "changeType": "add", "item": {"path": "/new.ts"}
        }))
        .unwrap();
        let diff = render_file_diff(&added, None, Some(b"new\n")).unwrap();
        assert!(diff.text.starts_with("--- /dev/null\n+++ b/new.ts\n"));
    }

    #[test]
    fn item_requests_encode_paths_and_require_immutable_commits() {
        let repository = "3411ebc1-d5aa-464f-9615-0b527bc66719";
        let commit = "ab".repeat(20);
        let url = item_url("team", repository, &commit, "/a path & part.ts").unwrap();
        let query = url
            .query_pairs()
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(query.get("path").unwrap(), "/a path & part.ts");
        assert_eq!(query.get("versionDescriptor.version").unwrap(), &commit);
        assert_eq!(
            query.get("versionDescriptor.versionType").unwrap(),
            "commit"
        );
        assert!(item_url("team", repository, "refs/heads/main", "/file").is_err());
    }

    #[test]
    fn list_preserves_pull_request_identity_and_pagination() {
        let pull = json!({
            "pullRequestId": 18, "title": "Update feature", "status": "active",
            "sourceRefName": "refs/heads/feature", "targetRefName": "refs/heads/main",
            "createdBy": {"displayName": "Contributor"}
        });
        let page = decode_page(json!({"value": [pull.clone()]}), 0).unwrap();
        assert_eq!(page.pulls[0].pull_request_id, 18);
        assert!(page.next_skip.is_none());
        let page = decode_page(json!({"value": vec![pull; PAGE_SIZE as usize]}), 50).unwrap();
        assert_eq!(page.next_skip, Some(100));
        assert!(decode_page(json!({"value": []}), 100)
            .unwrap()
            .pulls
            .is_empty());
    }

    #[test]
    fn browser_link_is_bound_to_the_selected_organization() {
        assert_eq!(
            browser_url(
                "example",
                "https://example@dev.azure.com/example/project/_git/repo",
                18
            )
            .unwrap(),
            "https://dev.azure.com/example/project/_git/repo/pullrequest/18"
        );
        assert!(browser_url(
            "example",
            "https://dev.azure.com/other/project/_git/repo",
            18
        )
        .is_err());
        assert!(browser_url(
            "example",
            "https://dev.azure.com.example/example/project/_git/repo",
            18
        )
        .is_err());
    }
}
