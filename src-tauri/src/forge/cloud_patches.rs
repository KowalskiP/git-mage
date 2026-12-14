use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use reqwest::{Client, Method, RequestBuilder, Response, StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{AppError, AppResult};

const API_ORIGIN: &str = "https://api.gitkraken.dev";
const MAX_METADATA_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const MAX_PATCH_BYTES: usize = 16 * 1024 * 1024;
static TEAM_ACTIVITY_ACCOUNT: Mutex<Option<String>> = Mutex::new(None);
const TEAM_ACTIVITY_ACCOUNT_KEY: &str = "gitkraken-team-activity-account";

fn credential_fingerprint(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.trim().as_bytes()))
}

fn account_from_record<'a>(record: &'a str, fingerprint: &str) -> Option<&'a str> {
    let (saved, user_id) = record.split_once(':')?;
    (saved == fingerprint && valid_id(user_id)).then_some(user_id)
}

fn team_activity_account(token: &str) -> Option<String> {
    let fingerprint = credential_fingerprint(token);
    if let Some(user_id) = TEAM_ACTIVITY_ACCOUNT
        .lock()
        .unwrap()
        .as_deref()
        .and_then(|record| account_from_record(record, &fingerprint))
    {
        return Some(user_id.to_owned());
    }
    let entry = crate::credentials::Entry::new(super::KEYCHAIN_SERVICE, TEAM_ACTIVITY_ACCOUNT_KEY).ok()?;
    let record = entry.get_password().ok()?;
    let user_id = account_from_record(&record, &fingerprint)?.to_owned();
    *TEAM_ACTIVITY_ACCOUNT.lock().unwrap() = Some(record);
    Some(user_id)
}

fn cache_team_activity_account(token: &str, user_id: &str) {
    let record = format!("{}:{user_id}", credential_fingerprint(token));
    if saved_credential()
        .ok()
        .flatten()
        .is_some_and(|saved| saved.trim() == token.trim())
    {
        if let Ok(entry) = crate::credentials::Entry::new(super::KEYCHAIN_SERVICE, TEAM_ACTIVITY_ACCOUNT_KEY) {
            let _ = entry.set_password(&record);
        }
    }
    *TEAM_ACTIVITY_ACCOUNT.lock().unwrap() = Some(record);
}

fn credential_entry() -> AppResult<crate::credentials::Entry> {
    crate::credentials::Entry::new(super::KEYCHAIN_SERVICE, "gitkraken")
        .map_err(|error| AppError::Msg(format!("GitKraken keychain: {error}")))
}

fn saved_credential() -> AppResult<Option<String>> {
    match credential_entry()?.get_password() {
        Ok(token) => Ok(Some(token)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(AppError::Msg(format!("GitKraken keychain: {error}"))),
    }
}

pub fn has_credential() -> AppResult<bool> {
    Ok(saved_credential()?.is_some())
}

pub fn resolve_credential(token: String) -> AppResult<String> {
    if token.trim().is_empty() {
        saved_credential()?.ok_or_else(|| {
            AppError::Msg(
                "Enter a GitKraken credential or save one in GitKraken account settings".into(),
            )
        })
    } else {
        Ok(token)
    }
}

pub async fn save_credential(token: &str) -> AppResult<()> {
    let token = token.trim();
    if token.is_empty() {
        return Err(AppError::Msg("Enter a GitKraken credential".into()));
    }
    // Validate the credential before replacing an existing saved credential.
    organizations(token).await?;
    credential_entry()?
        .set_password(token)
        .map_err(|error| AppError::Msg(format!("GitKraken keychain: {error}")))
}

pub fn clear_credential() -> AppResult<()> {
    match credential_entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(error) => return Err(AppError::Msg(format!("GitKraken keychain: {error}"))),
    }
    *TEAM_ACTIVITY_ACCOUNT.lock().unwrap() = None;
    if let Ok(entry) = crate::credentials::Entry::new(super::KEYCHAIN_SERVICE, TEAM_ACTIVITY_ACCOUNT_KEY) {
        let _ = entry.delete_credential();
    }
    Ok(())
}

#[derive(Deserialize)]
struct Envelope<T> {
    data: T,
}

#[derive(Deserialize)]
struct Draft {
    title: String,
    description: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftAccess {
    title: String,
    visibility: String,
    role: Option<String>,
    organization_id: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftUser {
    user_id: String,
    role: String,
}

#[derive(Deserialize, Serialize)]
pub struct OrganizationMember {
    id: String,
    name: String,
    email: String,
}

#[derive(Deserialize, Serialize)]
pub struct GitKrakenOrganization {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct OrganizationMembers {
    members: Vec<OrganizationMember>,
}

#[derive(Serialize)]
pub struct PatchAccess {
    draft: DraftAccess,
    users: Vec<DraftUser>,
    members: Option<Vec<OrganizationMember>>,
}

#[derive(Deserialize)]
struct Changeset {
    patches: Vec<CloudPatch>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudPatch {
    id: String,
    base_branch_name: Option<String>,
    base_commit_sha: String,
    git_repository_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudPatchDraft {
    title: String,
    description: Option<String>,
    patches: Vec<CloudPatch>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudPatchListItem {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    title: String,
    description: Option<String>,
    role: Option<String>,
    updated_at: Option<String>,
    is_published: bool,
    is_archived: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PatchDownload {
    secure_download_data: StorageLink,
}

#[derive(Deserialize)]
struct StorageLink {
    url: String,
    method: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    Public,
    Private,
    InviteOnly,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CollaboratorRole {
    Admin,
    Editor,
    Viewer,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum AccessChange {
    Visibility {
        visibility: Visibility,
    },
    Add {
        user_id: String,
        role: CollaboratorRole,
    },
    Remove {
        user_id: String,
    },
    Delete,
}

impl Visibility {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
            Self::InviteOnly => "invite_only",
        }
    }
}

#[derive(Deserialize)]
struct CreatedDraft {
    id: String,
}

#[derive(Deserialize)]
struct CreatedChangeset {
    patches: Vec<CreatedPatch>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreatedPatch {
    secure_upload_data: StorageLink,
}

pub struct PatchSource {
    pub base: String,
    pub branch: String,
    pub initial: String,
    pub bytes: Vec<u8>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchPreview {
    text: String,
    fingerprint: String,
}

impl PatchSource {
    pub fn fingerprint(&self) -> String {
        use sha2::{Digest, Sha256};

        let mut digest = Sha256::new();
        for field in [&self.base, &self.branch, &self.initial] {
            digest.update(field.as_bytes());
            digest.update([0]);
        }
        digest.update(&self.bytes);
        format!("{:x}", digest.finalize())
    }

    pub fn preview(self) -> AppResult<PatchPreview> {
        if self.bytes.is_empty() || self.bytes.len() > MAX_PATCH_BYTES {
            return Err(AppError::Msg(
                "Cloud Patch is empty or exceeds its size limit".into(),
            ));
        }
        let fingerprint = self.fingerprint();
        Ok(PatchPreview {
            text: String::from_utf8_lossy(&self.bytes).into_owned(),
            fingerprint,
        })
    }
}

#[derive(serde::Deserialize)]
pub struct MergePatchTarget {
    branch: String,
    remote: String,
}

pub fn patch_source(
    path: &str,
    commit: Option<&str>,
    merge_target: Option<&MergePatchTarget>,
) -> AppResult<PatchSource> {
    let git = |args: &[&str]| -> AppResult<Vec<u8>> {
        let output = crate::git::cmd::repo_git_command(path)
            .args(args)
            .output()?;
        if !output.status.success() {
            return Err(AppError::Git(
                String::from_utf8_lossy(&output.stderr).trim().into(),
            ));
        }
        Ok(output.stdout)
    };
    let sha = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).trim().to_owned();
    let branch = sha(git(&["rev-parse", "--abbrev-ref", "HEAD"])?);
    let (base, bytes) = if let Some(target) = merge_target {
        let local = format!("refs/heads/{}", target.branch);
        if commit.is_some() || sha(git(&["symbolic-ref", "HEAD"])?) != local {
            return Err(AppError::Git(
                "Expected the checked-out branch from the merge preview".into(),
            ));
        }
        let remote = format!("refs/remotes/{}", target.remote);
        git(&["check-ref-format", &remote])?;
        let head = sha(git(&[
            "rev-parse",
            "--verify",
            &format!("{local}^{{commit}}"),
        ])?);
        let tip = sha(git(&[
            "rev-parse",
            "--verify",
            &format!("{remote}^{{commit}}"),
        ])?);
        let base = sha(git(&["merge-base", &head, &tip])?);
        let bytes = git(&[
            "diff",
            "--binary",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            &base,
            &head,
            "--",
        ])?;
        (base, bytes)
    } else if let Some(commit) = commit {
        if !matches!(commit.len(), 40 | 64) || !commit.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(AppError::Git("Expected a complete commit ID".into()));
        }
        let parent = format!("{commit}^1");
        let base = sha(git(&["rev-parse", "--verify", &parent])?);
        let bytes = crate::git::range_patch(path, &[commit.to_owned()], false)?;
        (base, bytes)
    } else {
        let head = sha(git(&["rev-parse", "--verify", "HEAD"])?);
        let bytes = git(&[
            "diff",
            "--cached",
            "--binary",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            &head,
            "--",
        ])?;
        (head, bytes)
    };
    let initial = sha(git(&[
        "rev-list",
        "--first-parent",
        "--max-parents=0",
        &base,
    ])?);
    Ok(PatchSource {
        base,
        branch,
        initial,
        bytes,
    })
}

fn client() -> AppResult<Client> {
    crate::http::client_builder()
        .user_agent("GitMage")
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| AppError::Msg(format!("Could not initialize Cloud Patches: {error}")))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn draft_id(link: &str) -> AppResult<String> {
    let invalid = || AppError::Msg("Enter a GitKraken Cloud Patch link".into());
    let url = Url::parse(link.trim()).map_err(|_| invalid())?;
    if url.scheme() != "https"
        || url.host_str() != Some("gitkraken.dev")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid());
    }
    let id = url.path().strip_prefix("/drafts/").ok_or_else(invalid)?;
    if !valid_id(id) {
        return Err(invalid());
    }
    Ok(id.into())
}

pub async fn read_draft(link: &str, token: &str) -> AppResult<CloudPatchDraft> {
    let id = draft_id(link)?;
    let client = client()?;
    let draft: Draft = metadata(&client, &format!("/v1/drafts/{id}"), token).await?;
    let changesets: Vec<Changeset> =
        metadata(&client, &format!("/v1/drafts/{id}/changesets"), token).await?;
    Ok(CloudPatchDraft {
        title: draft.title,
        description: draft.description,
        patches: changesets
            .into_iter()
            .flat_map(|changeset| changeset.patches)
            .collect(),
    })
}

pub async fn list_drafts(token: &str) -> AppResult<Vec<CloudPatchListItem>> {
    let client = client()?;
    let mut items: Vec<CloudPatchListItem> = metadata(&client, "/v1/drafts", token).await?;
    items.retain(|item| {
        item.kind == "patch"
            && item.is_published
            && item.is_archived != Some(true)
            && valid_id(&item.id)
    });
    items.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
    Ok(items)
}

pub async fn read_patch_access(link: &str, token: &str) -> AppResult<PatchAccess> {
    let id = draft_id(link)?;
    let client = client()?;
    let path = format!("/v1/drafts/{id}");
    let draft: DraftAccess = metadata(&client, &path, token).await?;
    let users = metadata(&client, &format!("{path}/users"), token).await?;
    let members = match draft.organization_id.as_deref().filter(|id| valid_id(id)) {
        Some(org) => organization_members(&client, org, token).await.ok(),
        None => Some(Vec::new()),
    };
    Ok(PatchAccess {
        draft,
        users,
        members,
    })
}

async fn organization_members(
    client: &Client,
    org: &str,
    token: &str,
) -> AppResult<Vec<OrganizationMember>> {
    let request = api_request(
        client,
        Method::GET,
        &format!("/organization/{org}/members"),
        token,
    );
    let body = read_limited(send_api(request).await?, MAX_METADATA_BYTES).await?;
    let data: OrganizationMembers = serde_json::from_slice(&body)
        .map_err(|_| AppError::Msg("GitKraken returned invalid organization members".into()))?;
    Ok(data.members)
}

pub async fn organizations(token: &str) -> AppResult<Vec<GitKrakenOrganization>> {
    let client = client()?;
    let request = api_request(&client, Method::GET, "/user/organizations-light", token);
    let body = read_limited(send_api(request).await?, MAX_METADATA_BYTES).await?;
    let mut organizations: Vec<GitKrakenOrganization> = serde_json::from_slice(&body)
        .map_err(|_| AppError::Msg("GitKraken returned invalid organizations".into()))?;
    organizations.retain(|organization| valid_id(&organization.id));
    Ok(organizations)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RepoWip {
    pub(crate) user_id: String,
    pub(crate) base_remote: WipRef,
    pub(crate) head_remote: WipRef,
    pub(crate) local_head_commit_sha: String,
    pub(crate) files: Vec<WipFile>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WipRef {
    pub(crate) commit_sha: String,
    pub(crate) ref_name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WipFile {
    pub(crate) old_name: Option<String>,
    pub(crate) new_name: Option<String>,
    #[serde(default)]
    pub(crate) changes: Vec<WipRange>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WipRange {
    pub(crate) from_start: u64,
    pub(crate) from_count: u64,
}

fn team_activity_request(
    client: &Client,
    origin: &str,
    method: Method,
    repo_id: Option<&str>,
    organization: &str,
    token: &str,
) -> AppResult<RequestBuilder> {
    if !valid_id(organization)
        || repo_id.is_some_and(|id| {
            !matches!(id.len(), 40 | 64) || !id.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    {
        return Err(AppError::Msg(
            "Invalid GitKraken repository or organization identifier".into(),
        ));
    }
    let path = repo_id.map_or_else(
        || "/v1/repo-wip".to_owned(),
        |id| format!("/v1/repo-wip/{id}"),
    );
    Ok(api_request_at(client, origin, method, &path, token).header("gk-org-id", organization))
}

async fn send_team_request(request: RequestBuilder) -> AppResult<Response> {
    let response = request
        .send()
        .await
        .map_err(|_| AppError::Msg("Could not reach the GitKraken team activity API".into()))?;
    let status = response.status();
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return Err(AppError::Msg("GitKraken denied access to team activity. Check the credential and organization access.".into()));
    }
    if !status.is_success() {
        return Err(AppError::Msg(format!(
            "GitKraken team activity request failed (HTTP {status})"
        )));
    }
    Ok(response)
}

async fn read_team_activity(
    client: &Client,
    origin: &str,
    repo_id: &str,
    organization: &str,
    token: &str,
) -> AppResult<Vec<RepoWip>> {
    let request = team_activity_request(
        client,
        origin,
        Method::GET,
        Some(repo_id),
        organization,
        token,
    )?;
    let body = read_limited(send_team_request(request).await?, MAX_METADATA_BYTES).await?;
    serde_json::from_slice(&body)
        .map_err(|_| AppError::Msg("GitKraken returned invalid team activity".into()))
}

async fn repo_wips(repo_id: &str, organization: &str, token: &str) -> AppResult<Vec<RepoWip>> {
    read_team_activity(&client()?, API_ORIGIN, repo_id, organization, token).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudTeamConflict {
    user_id: String,
    branch: String,
    files: Vec<String>,
}

fn cloud_git(path: &str, args: &[&str]) -> AppResult<Vec<u8>> {
    let output = crate::git::cmd::repo_git_command(path)
        .args(args)
        .output()?;
    if !output.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&output.stderr).trim().into(),
        ));
    }
    Ok(output.stdout)
}

fn line_range(input: &str) -> Option<(u64, u64)> {
    let (start, count) = input.split_once(',').unwrap_or((input, "1"));
    Some((start.parse().ok()?, count.parse().ok()?))
}

fn old_line_range(line: &str) -> Option<(u64, u64)> {
    line_range(line.strip_prefix("@@ -")?.split_once(' ')?.0)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PublishedWipRef {
    repo_id: String,
    commit_sha: String,
    ref_name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PublishedWipRange {
    from_start: u64,
    from_count: u64,
    to_start: u64,
    to_count: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PublishedWipFile {
    old_name: Option<String>,
    new_name: Option<String>,
    changes: Vec<PublishedWipRange>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PublishedWip {
    base_remote: PublishedWipRef,
    head_remote: PublishedWipRef,
    local_head_commit_sha: String,
    files: Vec<PublishedWipFile>,
}

fn published_line_range(line: &str) -> Option<PublishedWipRange> {
    let (old, rest) = line.strip_prefix("@@ -")?.split_once(" +")?;
    let (new, _) = rest.split_once(' ')?;
    let (from_start, from_count) = line_range(old)?;
    let (to_start, to_count) = line_range(new)?;
    Some(PublishedWipRange {
        from_start,
        from_count,
        to_start,
        to_count,
    })
}

fn published_wip(path: &str, target: &str, branch: &str) -> AppResult<PublishedWip> {
    let checked_out = cloud_git(path, &["symbolic-ref", "--quiet", "HEAD"])?;
    if String::from_utf8_lossy(&checked_out).trim_end() != format!("refs/heads/{branch}") {
        return Err(AppError::Git(
            "The checked-out branch changed before sharing team activity".into(),
        ));
    }
    let (repo_id, base, head, tree) = crate::git::cloud_conflict_snapshot(path, target, branch)?;
    let remote_names = cloud_git(path, &["remote"])?;
    let target_name = String::from_utf8_lossy(&remote_names)
        .lines()
        .filter_map(|remote| target.strip_prefix(remote)?.strip_prefix('/'))
        .min_by_key(|name| name.len())
        .unwrap_or(target);
    let branch_merge = cloud_git(
        path,
        &["config", "--get", &format!("branch.{branch}.merge")],
    )
    .ok();
    let upstream_name = branch_merge
        .as_deref()
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .and_then(|name| name.trim().strip_prefix("refs/heads/"))
        .unwrap_or(branch);
    let upstream = cloud_git(
        path,
        &[
            "rev-parse",
            "--verify",
            &format!("{branch}@{{upstream}}^{{commit}}"),
        ],
    )
    .ok()
    .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned());
    let raw = cloud_git(
        path,
        &[
            "diff",
            "--name-status",
            "-z",
            "--find-renames",
            base.as_str(),
            tree.as_str(),
            "--",
        ],
    )?;
    let raw = std::str::from_utf8(&raw)
        .map_err(|error| AppError::Git(format!("Could not read team activity paths: {error}")))?;
    let mut fields = raw.split_terminator('\0');
    let mut files = Vec::new();
    while let (Some(kind), Some(file)) = (fields.next(), fields.next()) {
        let (old_name, new_name) = match kind.as_bytes().first() {
            Some(b'A') => (None, Some(file)),
            Some(b'D') => (Some(file), None),
            Some(b'R') => (Some(file), fields.next()),
            _ => (Some(file), Some(file)),
        };
        let mut args = vec![
            "--literal-pathspecs",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
            "--unified=0",
            &base,
            &tree,
            "--",
            file,
        ];
        if let Some(new_name) = new_name.filter(|name| *name != file) {
            args.push(new_name);
        }
        let diff = cloud_git(path, &args)?;
        files.push(PublishedWipFile {
            old_name: old_name.map(str::to_owned),
            new_name: new_name.map(str::to_owned),
            changes: String::from_utf8_lossy(&diff)
                .lines()
                .filter_map(published_line_range)
                .collect(),
        });
    }
    Ok(PublishedWip {
        base_remote: PublishedWipRef {
            repo_id: repo_id.clone(),
            commit_sha: base,
            ref_name: target_name.into(),
        },
        head_remote: PublishedWipRef {
            repo_id,
            ref_name: if upstream.is_some() {
                upstream_name
            } else {
                branch
            }
            .into(),
            commit_sha: upstream.unwrap_or_else(|| head.clone()),
        },
        local_head_commit_sha: head,
        files,
    })
}

async fn team_activity_snapshot(
    path: String,
    target: String,
    branch: String,
) -> AppResult<PublishedWip> {
    tauri::async_runtime::spawn_blocking(move || published_wip(&path, &target, &branch))
        .await
        .map_err(|error| AppError::Msg(format!("Inspect conflict branches: {error}")))?
}

fn encode_team_activity(payload: &PublishedWip) -> AppResult<Vec<u8>> {
    let body = serde_json::to_vec(payload)
        .map_err(|error| AppError::Msg(format!("Prepare team activity: {error}")))?;
    if body.len() > MAX_METADATA_BYTES {
        return Err(AppError::Msg("Team activity exceeds its size limit".into()));
    }
    Ok(body)
}

async fn send_team_activity(
    client: &Client,
    origin: &str,
    body: Vec<u8>,
    organization: &str,
    token: &str,
) -> AppResult<Option<String>> {
    let request = team_activity_request(client, origin, Method::POST, None, organization, token)?
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body);
    let response = send_team_request(request).await?;
    Ok(published_team_activity_account(response).await)
}

async fn published_team_activity_account(response: Response) -> Option<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct PublishedAccount {
        user_id: String,
    }

    // Older servers can acknowledge the write without returning an activity record.
    let body = read_limited(response, MAX_METADATA_BYTES).await.ok()?;
    let account = serde_json::from_slice::<PublishedAccount>(&body).ok()?;
    valid_id(&account.user_id).then_some(account.user_id)
}

async fn remove_team_activity(
    client: &Client,
    origin: &str,
    repo_id: &str,
    organization: &str,
    token: &str,
) -> AppResult<()> {
    let request = team_activity_request(
        client,
        origin,
        Method::DELETE,
        Some(repo_id),
        organization,
        token,
    )?;
    send_team_request(request).await?;
    Ok(())
}

pub async fn publish_team_activity(
    path: String,
    target: String,
    branch: String,
    organization: String,
    token: String,
) -> AppResult<()> {
    if !valid_id(&organization) {
        return Err(AppError::Msg(
            "Invalid GitKraken organization identifier".into(),
        ));
    }
    let payload = team_activity_snapshot(path, target, branch).await?;
    if payload.files.is_empty() {
        return Err(AppError::Msg(
            "There are no committed changes to share relative to the merge target".into(),
        ));
    }
    let token = resolve_credential(token)?;
    let user_id = send_team_activity(
        &client()?,
        API_ORIGIN,
        encode_team_activity(&payload)?,
        &organization,
        &token,
    )
    .await?;
    if let Some(user_id) = user_id {
        cache_team_activity_account(&token, &user_id);
    }
    Ok(())
}

pub async fn sync_team_activity(
    path: String,
    target: String,
    branch: String,
    organization: String,
    previous: Option<String>,
) -> AppResult<String> {
    if !valid_id(&organization) {
        return Err(AppError::Msg(
            "Invalid GitKraken organization identifier".into(),
        ));
    }
    let payload = team_activity_snapshot(path, target, branch).await?;
    let body = encode_team_activity(&payload)?;
    let fingerprint = format!("{:x}", Sha256::digest(&body));
    if previous.as_deref() == Some(&fingerprint) {
        return Ok(fingerprint);
    }
    let token = resolve_credential(String::new())?;
    if payload.files.is_empty() {
        remove_team_activity(
            &client()?,
            API_ORIGIN,
            &payload.base_remote.repo_id,
            &organization,
            &token,
        )
        .await?;
    } else if let Some(user_id) =
        send_team_activity(&client()?, API_ORIGIN, body, &organization, &token).await?
    {
        cache_team_activity_account(&token, &user_id);
    }
    Ok(fingerprint)
}

pub async fn withdraw_team_activity(
    path: String,
    organization: String,
    token: String,
) -> AppResult<()> {
    let repo_id = tauri::async_runtime::spawn_blocking(move || {
        cloud_git(
            &path,
            &["rev-list", "--first-parent", "--max-parents=0", "HEAD"],
        )
        .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
    })
    .await
    .map_err(|error| AppError::Msg(format!("Identify team activity repository: {error}")))??;
    remove_team_activity(
        &client()?,
        API_ORIGIN,
        &repo_id,
        &organization,
        &resolve_credential(token)?,
    )
    .await
}

fn ranges_overlap((start, count): (u64, u64), other: &WipRange) -> bool {
    let end = start.saturating_add(count);
    let other_end = other.from_start.saturating_add(other.from_count);
    match (count, other.from_count) {
        (0, 0) => start == other.from_start,
        (0, _) => start >= other.from_start && start < other_end,
        (_, 0) => other.from_start >= start && other.from_start < end,
        _ => start < other_end && other.from_start < end,
    }
}

fn team_head_already_included(path: &str, peer_head: &str, local_head: &str) -> bool {
    peer_head == local_head
        || (matches!(peer_head.len(), 40 | 64)
            && peer_head.bytes().all(|byte| byte.is_ascii_hexdigit())
            && crate::git::cmd::repo_git_command(path)
                .args(["merge-base", "--is-ancestor", peer_head, local_head])
                .output()
                .is_ok_and(|output| output.status.success()))
}

fn cloud_team_overlaps(
    path: &str,
    base: &str,
    head: &str,
    tree: &str,
    wips: Vec<RepoWip>,
    own_user_id: Option<&str>,
) -> AppResult<Vec<CloudTeamConflict>> {
    let names = cloud_git(
        path,
        &[
            "diff",
            "--name-status",
            "-z",
            "--no-renames",
            base,
            tree,
            "--",
        ],
    )?;
    let mut fields = names.split(|byte| *byte == 0);
    let mut local = std::collections::BTreeMap::new();
    while let (Some(kind), Some(file)) = (fields.next(), fields.next()) {
        if let Ok(file) = std::str::from_utf8(file) {
            local.insert(file, (kind, None));
        }
    }
    let mut conflicts = Vec::new();
    for wip in wips {
        if own_user_id == Some(wip.user_id.as_str())
            || wip.base_remote.commit_sha != base
            || team_head_already_included(path, &wip.local_head_commit_sha, head)
        {
            continue;
        }
        let mut files = std::collections::BTreeSet::new();
        for file in wip.files {
            let Some(name) = file.new_name.as_deref().or(file.old_name.as_deref()) else {
                continue;
            };
            let Some((kind, ranges)) = local.get_mut(name) else {
                continue;
            };
            let remote_deleted = file.new_name.is_none();
            if *kind == b"D" && remote_deleted {
                continue;
            }
            if *kind == b"D" || remote_deleted || *kind == b"A" || file.old_name.is_none() {
                files.insert(name.to_owned());
                continue;
            }
            if ranges.is_none() {
                let diff = cloud_git(
                    path,
                    &[
                        "--literal-pathspecs",
                        "diff",
                        "--no-color",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--no-renames",
                        "--unified=0",
                        base,
                        tree,
                        "--",
                        name,
                    ],
                )?;
                *ranges = Some(
                    String::from_utf8_lossy(&diff)
                        .lines()
                        .filter_map(old_line_range)
                        .collect::<Vec<_>>(),
                );
            }
            if ranges.as_ref().is_some_and(|ranges| {
                ranges.is_empty()
                    || file.changes.is_empty()
                    || ranges.iter().any(|range| {
                        file.changes
                            .iter()
                            .any(|other| ranges_overlap(*range, other))
                    })
            }) {
                files.insert(name.to_owned());
            }
        }
        if !files.is_empty() {
            conflicts.push(CloudTeamConflict {
                user_id: wip.user_id,
                branch: wip.head_remote.ref_name,
                files: files.into_iter().collect(),
            });
        }
    }
    Ok(conflicts)
}

pub async fn cloud_team_conflicts(
    path: String,
    target: String,
    branch: String,
    organization: String,
    token: String,
) -> AppResult<Vec<CloudTeamConflict>> {
    let repo_path = path.clone();
    let (root, base, head, tree) = tauri::async_runtime::spawn_blocking(move || {
        crate::git::cloud_conflict_snapshot(&repo_path, &target, &branch)
    })
    .await
    .map_err(|error| AppError::Msg(format!("Inspect conflict branches: {error}")))??;
    let token = resolve_credential(token)?;
    let wips = repo_wips(&root, &organization, &token).await?;
    let own_user_id = team_activity_account(&token);
    tauri::async_runtime::spawn_blocking(move || {
        cloud_team_overlaps(&path, &base, &head, &tree, wips, own_user_id.as_deref())
    })
    .await
    .map_err(|error| AppError::Msg(format!("Compare team activity: {error}")))?
}

fn organization_invite_request(
    client: &Client,
    organization: &str,
    email: &str,
    token: &str,
) -> AppResult<RequestBuilder> {
    let email = email.trim();
    let valid_email = email.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty()
            && !domain.is_empty()
            && !domain.contains('@')
            && !email.chars().any(|character| {
                character.is_whitespace()
                    || character.is_control()
                    || matches!(character, '<' | '>' | ',')
            })
    });
    if !valid_id(organization) || email.len() > 254 || !valid_email {
        return Err(AppError::Msg(
            "Enter one valid email address and select a GitKraken organization".into(),
        ));
    }
    Ok(api_request_at(
        client,
        "https://api.gitkraken.com",
        Method::POST,
        &format!("/organization/{organization}/invited-members"),
        token,
    )
    .json(&serde_json::json!({ "emails": [email] })))
}

pub async fn invite_conflict_author(organization: &str, email: &str, token: &str) -> AppResult<()> {
    let response = organization_invite_request(&client()?, organization, email, token)?
        .send()
        .await
        .map_err(|_| {
            AppError::Msg("Could not reach the GitKraken organization invitation API".into())
        })?;
    if !response.status().is_success() {
        return Err(AppError::Msg(format!(
            "GitKraken did not accept the invitation (HTTP {})",
            response.status()
        )));
    }
    Ok(())
}

pub async fn read_organization_members(
    org: &str,
    token: &str,
) -> AppResult<Vec<OrganizationMember>> {
    if !valid_id(org) {
        return Err(AppError::Msg("Invalid GitKraken organization ID".into()));
    }
    organization_members(&client()?, org, token).await
}

pub async fn change_patch_access(link: &str, token: &str, change: AccessChange) -> AppResult<()> {
    let id = draft_id(link)?;
    let client = client()?;
    let draft = format!("/v1/drafts/{id}");
    let users = format!("{draft}/users");
    let invalid_user = || AppError::Msg("Invalid GitKraken collaborator ID".into());
    let request = match change {
        AccessChange::Visibility { visibility } => {
            api_request(&client, Method::PATCH, &draft, token)
                .json(&serde_json::json!({ "visibility": visibility.as_str() }))
        }
        AccessChange::Add { user_id, role } => {
            if !valid_id(&user_id) {
                return Err(invalid_user());
            }
            api_request(&client, Method::POST, &users, token).json(
                &serde_json::json!({ "id": id, "users": [{ "userId": user_id, "role": role }] }),
            )
        }
        AccessChange::Remove { user_id } => {
            if !valid_id(&user_id) {
                return Err(invalid_user());
            }
            api_request(
                &client,
                Method::DELETE,
                &format!("{users}/{user_id}"),
                token,
            )
        }
        AccessChange::Delete => api_request(&client, Method::DELETE, &draft, token),
    };
    send_api(request).await?;
    Ok(())
}

pub async fn download_patch(id: &str, token: &str) -> AppResult<Vec<u8>> {
    if !valid_id(id) {
        return Err(AppError::Msg(
            "Invalid GitKraken Cloud Patch identifier".into(),
        ));
    }
    let client = client()?;
    let patch: PatchDownload = metadata(&client, &format!("/v1/patches/{id}"), token).await?;
    let request = download_request(&client, patch.secure_download_data)?;
    let response = request
        .send()
        .await
        .map_err(|_| AppError::Msg("Could not reach Cloud Patch storage".into()))?;
    read_limited(response, MAX_PATCH_BYTES).await
}

fn download_request(client: &Client, link: StorageLink) -> AppResult<reqwest::RequestBuilder> {
    signed_storage_request(client, link, Method::GET, API_ORIGIN)
}

fn signed_storage_request(
    client: &Client,
    link: StorageLink,
    method: Method,
    api_origin: &str,
) -> AppResult<RequestBuilder> {
    let invalid = || AppError::Msg("Invalid Cloud Patch storage link".into());
    let url = Url::parse(&link.url).map_err(|_| invalid())?;
    let local_fixture = cfg!(test)
        && api_origin.starts_with("http://127.0.0.1:")
        && url.origin().ascii_serialization() == api_origin;
    if link.method != method.as_str()
        || (url.scheme() != "https" && !local_fixture)
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    // Never use the GitKraken bearer token on the storage server.
    let mut headers = reqwest::header::HeaderMap::new();
    let default = if method == Method::GET {
        reqwest::header::ACCEPT
    } else {
        reqwest::header::CONTENT_TYPE
    };
    headers.insert(
        default,
        reqwest::header::HeaderValue::from_static("text/plain"),
    );
    for (name, value) in link.headers {
        let header =
            reqwest::header::HeaderName::from_bytes(name.as_bytes()).map_err(|_| invalid())?;
        if matches!(
            header.as_str(),
            "authorization" | "cookie" | "proxy-authorization" | "host"
        ) {
            return Err(invalid());
        }
        let value = reqwest::header::HeaderValue::from_str(&value).map_err(|_| invalid())?;
        headers.insert(header, value);
    }
    Ok(client.request(method, url).headers(headers))
}

pub async fn publish_patch(
    source: PatchSource,
    title: &str,
    description: &str,
    visibility: Visibility,
    token: &str,
) -> AppResult<String> {
    publish_with_client(
        &client()?,
        API_ORIGIN,
        source,
        title,
        description,
        visibility,
        token,
    )
    .await
}

async fn publish_with_client(
    client: &Client,
    api_origin: &str,
    source: PatchSource,
    title: &str,
    description: &str,
    visibility: Visibility,
    token: &str,
) -> AppResult<String> {
    if source.bytes.is_empty() || source.bytes.len() > MAX_PATCH_BYTES {
        return Err(AppError::Msg(
            "Cloud Patch is empty or exceeds its size limit".into(),
        ));
    }
    if title.trim().is_empty() || token.trim().is_empty() {
        return Err(AppError::Msg(
            "Enter a title and a GitKraken credential".into(),
        ));
    }

    let create = serde_json::json!({
        "type": "patch",
        "title": title.trim(),
        "description": description.trim(),
        "visibility": visibility.as_str(),
    });
    let draft: CreatedDraft = decode_metadata(
        send_api(
            api_request_at(client, api_origin, Method::POST, "/v1/drafts", token).json(&create),
        )
        .await?,
    )
    .await?;
    if !valid_id(&draft.id) {
        return Err(AppError::Msg(
            "GitKraken returned an invalid draft identifier".into(),
        ));
    }
    let draft_path = format!("/v1/drafts/{}", draft.id);
    let link = format!("https://gitkraken.dev/drafts/{}", draft.id);
    let publish = async {
        let changeset = serde_json::json!({
            "patches": [{
                "baseCommitSha": source.base,
                "baseBranchName": source.branch,
                "gitRepoData": { "initialCommitSha": source.initial },
            }],
        });
        let changeset: CreatedChangeset = decode_metadata(
            send_api(
                api_request_at(
                    client,
                    api_origin,
                    Method::POST,
                    &format!("{draft_path}/changesets"),
                    token,
                )
                .json(&changeset),
            )
            .await?,
        )
        .await?;
        let [patch]: [CreatedPatch; 1] = changeset.patches.try_into().map_err(|_| {
            AppError::Msg("GitKraken did not return one patch upload target".into())
        })?;
        let stored =
            signed_storage_request(client, patch.secure_upload_data, Method::PUT, api_origin)?
                .body(source.bytes)
                .send()
                .await
                .map_err(|_| AppError::Msg("Could not reach Cloud Patch storage".into()))?;
        require_success(stored.status())?;
        let published = send_api(api_request_at(
            client,
            api_origin,
            Method::POST,
            &format!("{draft_path}/publish"),
            token,
        ))
        .await?;
        require_success(published.status())
    }
    .await;
    publish.map_err(|error| {
        AppError::Msg(format!(
            "{error}. Check the draft at {link} before trying again."
        ))
    })?;
    Ok(link)
}

async fn metadata<T: DeserializeOwned>(client: &Client, path: &str, token: &str) -> AppResult<T> {
    decode_metadata(send_api(api_request(client, Method::GET, path, token)).await?).await
}

fn api_request(client: &Client, method: Method, path: &str, token: &str) -> RequestBuilder {
    api_request_at(client, API_ORIGIN, method, path, token)
}

fn api_request_at(
    client: &Client,
    origin: &str,
    method: Method,
    path: &str,
    token: &str,
) -> RequestBuilder {
    client
        .request(method, format!("{origin}{path}"))
        .bearer_auth(token.trim())
        .header(reqwest::header::ACCEPT, "application/json")
}

async fn send_api(request: RequestBuilder) -> AppResult<Response> {
    let response = request
        .send()
        .await
        .map_err(|_| AppError::Msg("Could not reach the GitKraken Cloud Patches API".into()))?;
    if matches!(
        response.status(),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
    ) {
        return Err(AppError::Msg("GitKraken denied access to the Cloud Patch. Check the credential and patch permissions.".into()));
    }
    require_success(response.status())?;
    Ok(response)
}

async fn decode_metadata<T: DeserializeOwned>(response: Response) -> AppResult<T> {
    let body = read_limited(response, MAX_METADATA_BYTES).await?;
    serde_json::from_slice::<Envelope<T>>(&body)
        .map(|envelope| envelope.data)
        .map_err(|_| AppError::Msg("GitKraken returned invalid Cloud Patch metadata".into()))
}

fn require_success(status: StatusCode) -> AppResult<()> {
    if status.is_success() {
        Ok(())
    } else {
        Err(AppError::Msg(format!(
            "Cloud Patch request failed (HTTP {status})"
        )))
    }
}

async fn read_limited(mut response: Response, max_bytes: usize) -> AppResult<Vec<u8>> {
    require_success(response.status())?;
    let too_large = || AppError::Msg("Cloud Patch response exceeds its size limit".into());
    if response
        .content_length()
        .is_some_and(|length| length > max_bytes as u64)
    {
        return Err(too_large());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| AppError::Msg("Could not read the Cloud Patch response".into()))?
    {
        if chunk.len() > max_bytes - body.len() {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publishes_the_uploaded_patch_only_after_storage_accepts_it() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        for storage_status in [200, 500] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let storage_url = format!("{origin}/storage?signature=fixture");
            let server = std::thread::spawn(move || {
                let mut responses = vec![
                    (
                        "POST /v1/drafts HTTP/1.1",
                        "200 OK",
                        r#"{"data":{"id":"fixture-patch"}}"#.to_owned(),
                    ),
                    (
                        "POST /v1/drafts/fixture-patch/changesets HTTP/1.1",
                        "200 OK",
                        serde_json::json!({ "data": { "patches": [{
                            "secureUploadData": { "url": storage_url, "method": "PUT",
                                "headers": { "Content-Type": "application/octet-stream" } },
                        }] } })
                        .to_string(),
                    ),
                    (
                        "PUT /storage?signature=fixture HTTP/1.1",
                        if storage_status == 200 {
                            "200 OK"
                        } else {
                            "500 Internal Server Error"
                        },
                        String::new(),
                    ),
                ];
                if storage_status == 200 {
                    responses.push((
                        "POST /v1/drafts/fixture-patch/publish HTTP/1.1",
                        "204 No Content",
                        String::new(),
                    ));
                }
                for (line, status, response) in responses {
                    let deadline = std::time::Instant::now() + Duration::from_secs(8);
                    let mut stream = loop {
                        match listener.accept() {
                            Ok((stream, _)) => break stream,
                            Err(error)
                                if error.kind() == std::io::ErrorKind::WouldBlock
                                    && std::time::Instant::now() < deadline =>
                            {
                                std::thread::sleep(Duration::from_millis(10))
                            }
                            Err(error) => panic!("Fixture did not receive {line}: {error}"),
                        }
                    };
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(4)))
                        .unwrap();
                    let mut reader = BufReader::new(&stream);
                    let mut request_line = String::new();
                    reader.read_line(&mut request_line).unwrap();
                    assert_eq!(request_line.trim(), line);
                    let mut headers = BTreeMap::new();
                    for header in reader.by_ref().lines() {
                        let header = header.unwrap();
                        if header.is_empty() {
                            break;
                        }
                        let (name, value) = header.split_once(':').unwrap();
                        assert!(headers
                            .insert(name.to_ascii_lowercase(), value.trim().to_owned())
                            .is_none());
                    }
                    let length = headers
                        .get("content-length")
                        .map_or(0, |value| value.parse().unwrap());
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    if line.starts_with("PUT") {
                        assert!(!headers.contains_key("authorization"));
                        assert_eq!(headers["content-type"], "application/octet-stream");
                        assert_eq!(body, b"fixture patch bytes");
                    } else {
                        assert_eq!(headers["authorization"], "Bearer fixture-token");
                    }
                    if line == "POST /v1/drafts HTTP/1.1" {
                        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(json["visibility"], "invite_only");
                    }
                    if line.contains("/changesets") {
                        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(json["patches"][0]["baseCommitSha"], "base");
                        assert_eq!(
                            json["patches"][0]["gitRepoData"]["initialCommitSha"],
                            "initial"
                        );
                    }
                    write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
                }
            });
            let client = Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap();
            let result = tauri::async_runtime::block_on(publish_with_client(
                &client,
                &origin,
                PatchSource {
                    base: "base".into(),
                    branch: "main".into(),
                    initial: "initial".into(),
                    bytes: b"fixture patch bytes".to_vec(),
                },
                "Fixture",
                "",
                Visibility::InviteOnly,
                "fixture-token",
            ));
            server.join().unwrap();
            if storage_status == 200 {
                assert_eq!(
                    result.unwrap(),
                    "https://gitkraken.dev/drafts/fixture-patch"
                );
            } else {
                let error = result.unwrap_err().to_string();
                assert!(error.contains("HTTP 500"));
                assert!(error.contains("https://gitkraken.dev/drafts/fixture-patch"));
            }
        }
    }

    #[test]
    fn prepares_staged_changes_or_the_selected_commit_without_unstaged_content() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().to_str().unwrap();
        let git = |args: &[&str]| {
            let result = crate::git::cmd::repo_git_command(path)
                .args(args)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            String::from_utf8_lossy(&result.stdout).trim().to_owned()
        };
        git(&["init", "-b", "main"]);
        git(&["config", "user.name", "Patch Tester"]);
        git(&["config", "user.email", "patch@example.test"]);
        git(&["config", "commit.gpgsign", "false"]);
        git(&["commit", "--allow-empty", "-m", "Initial"]);
        let initial = git(&["rev-parse", "HEAD"]);
        let file = fixture.path().join("message.txt");
        std::fs::write(&file, "first commit\n").unwrap();
        git(&["add", "message.txt"]);
        git(&["commit", "-m", "Add message"]);
        let head = git(&["rev-parse", "HEAD"]);
        std::fs::write(&file, "staged change\n").unwrap();
        git(&["add", "message.txt"]);
        std::fs::write(&file, "unstaged change\n").unwrap();

        let staged = patch_source(path, None, None).unwrap();
        assert_eq!(staged.base, head);
        assert_eq!(staged.initial, initial);
        let staged_text = String::from_utf8_lossy(&staged.bytes);
        assert!(staged_text.contains("+staged change"));
        assert!(!staged_text.contains("unstaged change"));
        let selected = patch_source(path, Some(&head), None).unwrap();
        assert_eq!(selected.base, initial);
        assert!(String::from_utf8_lossy(&selected.bytes).contains("+first commit"));

        let tree = git(&["rev-parse", &format!("{initial}^{{tree}}")]);
        let remote_tip = git(&["commit-tree", &tree, "-p", &initial, "-m", "Remote commit"]);
        git(&["update-ref", "refs/remotes/origin/other", &remote_tip]);
        let mut target = MergePatchTarget {
            branch: "main".into(),
            remote: "origin/other".into(),
        };
        let branch_patch = patch_source(path, None, Some(&target)).unwrap();
        assert_eq!(branch_patch.base, initial);
        assert_eq!(branch_patch.bytes, selected.bytes);
        target.branch = "other".into();
        assert!(patch_source(path, None, Some(&target)).is_err());
    }

    #[test]
    fn team_activity_reads_shares_and_withdraws_via_the_scoped_http_api() {
        use std::{
            io::{BufRead, BufReader, Read, Write},
            net::TcpListener,
        };

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let root = "a".repeat(40);
        let path = format!("/v1/repo-wip/{root}");
        let fixture = r#"[{"userId":"peer","baseRemote":{"commitSha":"base","refName":"main"},"headRemote":{"commitSha":"head","refName":"topic"},"localHeadCommitSha":"head","files":[]}]"#;
        let server = std::thread::spawn(move || {
            let operations = [
                (format!("GET {path} HTTP/1.1"), "200 OK", fixture),
                (
                    "POST /v1/repo-wip HTTP/1.1".into(),
                    "200 OK",
                    r#"{"userId":"current-user"}"#,
                ),
                (format!("DELETE {path} HTTP/1.1"), "204 No Content", ""),
                (format!("GET {path} HTTP/1.1"), "403 Forbidden", ""),
            ];
            for (method, status, response) in operations {
                let deadline = std::time::Instant::now() + Duration::from_secs(8);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error)
                            if error.kind() == std::io::ErrorKind::WouldBlock
                                && std::time::Instant::now() < deadline =>
                        {
                            std::thread::sleep(Duration::from_millis(10))
                        }
                        Err(error) => panic!("Fixture did not receive {method}: {error}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(4)))
                    .unwrap();
                let mut reader = BufReader::new(&stream);
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                assert_eq!(request_line.trim(), method);
                let headers = reader
                    .by_ref()
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|line| !line.is_empty())
                    .map(|line| {
                        let (key, value) = line.split_once(':').unwrap();
                        (key.to_ascii_lowercase(), value.trim().to_owned())
                    })
                    .collect::<BTreeMap<_, _>>();
                assert_eq!(headers["gk-org-id"], "org-1");
                assert_eq!(headers["authorization"], "Bearer synthetic-token");
                if method.starts_with("POST ") {
                    assert_eq!(headers["content-type"], "application/json");
                    let mut body = vec![0; headers["content-length"].parse().unwrap()];
                    reader.read_exact(&mut body).unwrap();
                    assert_eq!(body, br#"{"files":[]}"#);
                }
                write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
            }
        });

        tauri::async_runtime::block_on(async {
            let client = client().unwrap();
            let activity = read_team_activity(&client, &origin, &root, "org-1", "synthetic-token")
                .await
                .unwrap();
            assert_eq!(activity[0].head_remote.ref_name, "topic");
            let user_id = send_team_activity(
                &client,
                &origin,
                br#"{"files":[]}"#.to_vec(),
                "org-1",
                "synthetic-token",
            )
            .await
            .unwrap();
            assert_eq!(user_id.as_deref(), Some("current-user"));
            let fingerprint = credential_fingerprint("synthetic-token");
            let record = format!("{fingerprint}:{}", user_id.unwrap());
            assert_eq!(account_from_record(&record, &fingerprint), Some("current-user"));
            assert_eq!(account_from_record(&record, &credential_fingerprint("other-token")), None);
            remove_team_activity(&client, &origin, &root, "org-1", "synthetic-token")
                .await
                .unwrap();
            let error = read_team_activity(&client, &origin, &root, "org-1", "synthetic-token")
                .await
                .err()
                .unwrap();
            assert!(error.to_string().contains("denied access to team activity"));
        });
        server.join().unwrap();
    }

    #[test]
    fn invites_only_one_address_to_the_selected_organization() {
        let client = client().unwrap();
        let request =
            organization_invite_request(&client, "org-1", " peer@example.test ", "fixture-token")
                .unwrap()
                .build()
                .unwrap();
        assert_eq!(request.method(), Method::POST);
        assert_eq!(
            request.url().as_str(),
            "https://api.gitkraken.com/organization/org-1/invited-members"
        );
        let body = request.body().unwrap().as_bytes().unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(body).unwrap(),
            serde_json::json!({
                "emails": ["peer@example.test"],
            })
        );
        assert!(organization_invite_request(
            &client,
            "org-1",
            "a@example.test,b@example.test",
            "fixture-token"
        )
        .is_err());
    }

    #[test]
    fn scopes_team_activity_requests_to_the_selected_organization() {
        let client = client().unwrap();
        let root = "a".repeat(40);
        for (method, id) in [
            (Method::GET, Some(root.as_str())),
            (Method::POST, None),
            (Method::DELETE, Some(root.as_str())),
        ] {
            let request = team_activity_request(
                &client,
                API_ORIGIN,
                method.clone(),
                id,
                "org-1",
                "fixture-token",
            )
            .unwrap()
            .build()
            .unwrap();
            assert_eq!(request.method(), method);
            assert_eq!(request.url().host_str(), Some("api.gitkraken.dev"));
            assert_eq!(
                request.url().path(),
                id.map_or("/v1/repo-wip".into(), |id| format!("/v1/repo-wip/{id}"))
            );
            assert_eq!(request.headers()["gk-org-id"], "org-1");
            assert_eq!(request.headers()["authorization"], "Bearer fixture-token");
        }
        assert!(team_activity_request(
            &client,
            API_ORIGIN,
            Method::DELETE,
            Some("../other"),
            "org-1",
            "fixture-token"
        )
        .is_err());
    }

    #[test]
    fn compares_fetched_team_activity_to_committed_line_ranges() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().to_str().unwrap();
        let git = |args: &[&str]| cloud_git(path, args).unwrap();
        git(&["init", "-b", "main"]);
        git(&["config", "user.name", "Patch Tester"]);
        git(&["config", "user.email", "patch@example.test"]);
        git(&["config", "commit.gpgsign", "false"]);
        let content = fixture.path().join("message.txt");
        std::fs::write(&content, "one\ntwo\nthree\nfour\n").unwrap();
        git(&["add", "message.txt"]);
        git(&["commit", "-m", "Base"]);
        git(&[
            "config",
            "remote.team.url",
            "https://example.invalid/team/project",
        ]);
        git(&[
            "config",
            "remote.team/origin.url",
            "https://example.invalid/team/project",
        ]);
        git(&["update-ref", "refs/remotes/team/origin/main", "HEAD"]);
        git(&["checkout", "-b", "topic"]);
        std::fs::write(&content, "one\nlocal\nthree\nfour\n").unwrap();
        git(&["commit", "-am", "Topic"]);
        let included = String::from_utf8_lossy(&git(&["rev-parse", "HEAD"]))
            .trim()
            .to_owned();
        git(&["commit", "--allow-empty", "-m", "New topic tip"]);
        std::fs::write(&content, "dirty\nlocal\nthree\nfour\n").unwrap();

        let (root, base, head, tree) =
            crate::git::cloud_conflict_snapshot(path, "team/origin/main", "topic").unwrap();
        assert_eq!(root, base);
        let publication =
            serde_json::to_value(published_wip(path, "team/origin/main", "topic").unwrap())
                .unwrap();
        assert_eq!(publication["baseRemote"]["refName"], "main");
        assert_eq!(publication["baseRemote"]["repoId"], root);
        assert_eq!(publication["headRemote"]["refName"], "topic");
        assert_eq!(publication["localHeadCommitSha"], head);
        assert_eq!(
            publication["files"],
            serde_json::json!([{
                "oldName": "message.txt", "newName": "message.txt",
                "changes": [{ "fromStart": 2, "fromCount": 1, "toStart": 2, "toCount": 1 }]
            }])
        );
        assert!(!publication.to_string().contains("dirty"));
        use sha2::{Digest, Sha256};
        let payload = published_wip(path, "team/origin/main", "topic").unwrap();
        let fingerprint = format!(
            "{:x}",
            Sha256::digest(encode_team_activity(&payload).unwrap())
        );
        let repeated = tauri::async_runtime::block_on(sync_team_activity(
            path.to_owned(),
            "team/origin/main".into(),
            "topic".into(),
            "org-1".into(),
            Some(fingerprint.clone()),
        ))
        .unwrap();
        assert_eq!(repeated, fingerprint);
        let activity = |branch: &str, line: u64| {
            serde_json::json!({
                "userId": "peer",
                "baseRemote": { "commitSha": base, "refName": "main" },
                "headRemote": { "commitSha": "remote-tip", "refName": branch },
                "localHeadCommitSha": "peer-tip",
                "files": [{
                    "oldName": "message.txt", "newName": "message.txt",
                    "changes": [{ "fromStart": line, "fromCount": 1 }]
                }],
            })
        };
        let mut stale = activity("peer/already-included", 2);
        stale["localHeadCommitSha"] = serde_json::json!(included);
        let mut own_previous_tip = activity("topic/previous-tip", 2);
        own_previous_tip["userId"] = serde_json::json!("current-user");
        let wips = serde_json::from_value(serde_json::json!([
            stale,
            own_previous_tip,
            activity("peer/overlap", 2),
            activity("peer/dirty-only", 1),
            activity("peer/disjoint", 4)
        ]))
        .unwrap();
        let conflicts =
            cloud_team_overlaps(path, &base, &head, &tree, wips, Some("current-user")).unwrap();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].branch, "peer/overlap");
        assert_eq!(conflicts[0].files, ["message.txt"]);
        assert_eq!(
            std::fs::read_to_string(content).unwrap(),
            "dirty\nlocal\nthree\nfour\n"
        );
    }

    #[test]
    fn public_draft_links_only_accept_the_gitkraken_origin_and_one_identifier() {
        assert_eq!(
            draft_id("https://gitkraken.dev/drafts/a-123?source=share").unwrap(),
            "a-123"
        );
        for link in [
            "https://gitkraken.dev.example.com/drafts/a-123",
            "https://gitkraken.dev:8443/drafts/a-123",
            "https://user@gitkraken.dev/drafts/a-123",
            "https://gitkraken.dev/drafts/a-123/extra",
            "https://gitkraken.dev/drafts/a%2F123",
            "http://gitkraken.dev/drafts/a-123",
        ] {
            assert!(draft_id(link).is_err(), "{link}");
        }
    }

    #[test]
    fn signed_storage_request_uses_only_the_download_headers() {
        let client = client().unwrap();
        let link = |headers| StorageLink {
            url: "https://storage.example.test/object?signature=signed".into(),
            method: "GET".into(),
            headers,
        };
        let request = download_request(&client, link(BTreeMap::new()))
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(request.url().host_str(), Some("storage.example.test"));
        assert!(!request
            .headers()
            .contains_key(reqwest::header::AUTHORIZATION));
        assert!(download_request(
            &client,
            link(BTreeMap::from([(
                "Authorization".into(),
                "Bearer secret".into()
            ),]))
        )
        .is_err());
    }
}
