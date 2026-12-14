pub mod pulls;

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::async_runtime::Mutex;

use crate::error::{AppError, AppResult};

const LOGIN: &str = "https://login.microsoftonline.com/organizations/oauth2/v2.0/";
const SCOPE: &str = "499b84ac-1321-427f-aa17-267ca6975798/.default offline_access";
const PROFILE: &str =
    "https://app.vssps.visualstudio.com/_apis/profile/profiles/me?api-version=7.1";
const ACCOUNTS: &str = "https://app.vssps.visualstudio.com/_apis/accounts?api-version=7.1";
pub const GIT_AUTH_CONFIG: &str = "gitmage.azureDevOpsRemote";
static PENDING: Mutex<Option<Pending>> = Mutex::const_new(None);
static CREDENTIAL: Mutex<()> = Mutex::const_new(());

#[derive(Deserialize, Serialize)]
struct Session {
    client_id: String,
    access_token: String,
    refresh_token: String,
    expires_at: u64,
}

#[derive(Deserialize)]
struct DeviceCode {
    device_code: String,
    user_code: String,
    expires_in: u64,
    interval: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DevicePrompt {
    id: String,
    user_code: String,
}

struct Pending {
    id: String,
    client_id: String,
    device_code: String,
    expires: Instant,
    next_poll: Instant,
    interval: Duration,
    polling: bool,
}

fn entry() -> AppResult<crate::credentials::Entry> {
    crate::credentials::Entry::new(super::KEYCHAIN_SERVICE, "azure-devops:entra")
        .map_err(|error| AppError::Msg(format!("Azure DevOps keychain: {error}")))
}

pub fn connected() -> AppResult<bool> {
    Ok(read_session()?.is_some())
}

fn read_session() -> AppResult<Option<Session>> {
    match entry()?.get_password() {
        Ok(value) => serde_json::from_str(&value)
            .map(Some)
            .map_err(|_| sign_in_required()),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(AppError::Msg(format!("Azure DevOps keychain: {error}"))),
    }
}

fn save_session(session: &Session) -> AppResult<()> {
    let password = serde_json::to_string(session)
        .map_err(|_| AppError::Msg("Could not save the Azure DevOps session".into()))?;
    entry()?
        .set_password(&password)
        .map_err(|error| AppError::Msg(format!("Azure DevOps keychain: {error}")))
}

pub async fn disconnect() -> AppResult<()> {
    let _credential = CREDENTIAL.lock().await;
    *PENDING.lock().await = None;
    match entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(AppError::Msg(format!("Azure DevOps keychain: {error}"))),
    }
}

fn client() -> AppResult<Client> {
    crate::http::client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| AppError::Msg("Could not initialize the Azure DevOps client".into()))
}

fn sign_in_required() -> AppError {
    AppError::Msg("Sign in to Azure DevOps again to continue".into())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

async fn oauth_post(endpoint: &str, fields: &[(&str, &str)]) -> AppResult<Value> {
    let mut url = Url::parse(LOGIN)
        .expect("fixed Microsoft Entra URL")
        .join(endpoint)
        .map_err(|_| AppError::Msg("Invalid Microsoft Entra OAuth endpoint".into()))?;
    let form = url
        .query_pairs_mut()
        .extend_pairs(fields.iter().copied())
        .finish();
    let body = form.query().unwrap_or_default().to_owned();
    url.set_query(None);
    let response = client()?
        .post(url)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .header(reqwest::header::ACCEPT, "application/json")
        .body(body)
        .send()
        .await
        .map_err(|_| AppError::Msg("Could not reach Microsoft Entra".into()))?;
    let status = response.status();
    let reply: Value = response.json().await.map_err(|_| {
        AppError::Msg(format!(
            "Unexpected Microsoft Entra response (HTTP {status})"
        ))
    })?;
    if !status.is_success() && !reply["error"].is_string() {
        return Err(AppError::Msg(format!(
            "Microsoft Entra returned HTTP {status}"
        )));
    }
    Ok(reply)
}

fn parse_session(
    client_id: &str,
    reply: &Value,
    previous_refresh: Option<&str>,
    time: u64,
) -> AppResult<Session> {
    if matches!(
        reply["error"].as_str(),
        Some("invalid_grant" | "interaction_required" | "consent_required")
    ) {
        return Err(sign_in_required());
    }
    let invalid =
        || AppError::Msg("Microsoft Entra did not return a usable Azure DevOps session".into());
    let access_token = reply["access_token"]
        .as_str()
        .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_graphic()))
        .ok_or_else(invalid)?;
    let refresh_token = reply["refresh_token"]
        .as_str()
        .filter(|value| !value.is_empty())
        .or(previous_refresh)
        .ok_or_else(invalid)?;
    let expires_in = reply["expires_in"]
        .as_u64()
        .filter(|time| *time > 0)
        .ok_or_else(invalid)?;
    Ok(Session {
        client_id: client_id.into(),
        access_token: access_token.into(),
        refresh_token: refresh_token.into(),
        expires_at: time.saturating_add(expires_in),
    })
}

fn guid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

pub async fn begin(client_id: String) -> AppResult<DevicePrompt> {
    if !guid(&client_id) {
        return Err(AppError::Msg(
            "Enter a Microsoft Entra application client ID".into(),
        ));
    }
    let response = oauth_post("devicecode", &[("client_id", &client_id), ("scope", SCOPE)]).await?;
    let code: DeviceCode = serde_json::from_value(response).map_err(|_| AppError::Msg(
        "Microsoft Entra could not issue a device code. Check the client ID and public client configuration".into(),
    ))?;
    let mut bytes = [0; 24];
    getrandom::fill(&mut bytes)
        .map_err(|_| AppError::Msg("Could not start Microsoft Entra sign-in".into()))?;
    let id = URL_SAFE_NO_PAD.encode(bytes);
    let now = Instant::now();
    let interval = Duration::from_secs(code.interval.clamp(1, 900));
    *PENDING.lock().await = Some(Pending {
        id: id.clone(),
        client_id,
        device_code: code.device_code,
        expires: now + Duration::from_secs(code.expires_in.min(900)),
        next_poll: now + interval,
        interval,
        polling: false,
    });
    Ok(DevicePrompt {
        id,
        user_code: code.user_code,
    })
}

pub async fn cancel(id: &str) {
    let mut pending = PENDING.lock().await;
    if pending.as_ref().is_some_and(|request| request.id == id) {
        *pending = None;
    }
}

pub async fn poll(id: &str) -> AppResult<bool> {
    let (client_id, device_code) = {
        let mut pending = PENDING.lock().await;
        let flow = pending
            .as_mut()
            .filter(|flow| flow.id == id)
            .ok_or_else(sign_in_required)?;
        let now = Instant::now();
        if now >= flow.expires {
            *pending = None;
            return Err(sign_in_required());
        }
        if flow.polling || now < flow.next_poll {
            return Ok(false);
        }
        flow.polling = true;
        flow.next_poll = now + flow.interval;
        (flow.client_id.clone(), flow.device_code.clone())
    };
    let reply = oauth_post(
        "token",
        &[
            ("client_id", &client_id),
            ("device_code", &device_code),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ],
    )
    .await;
    let _credential = CREDENTIAL.lock().await;
    let mut pending = PENDING.lock().await;
    let flow = pending
        .as_mut()
        .filter(|flow| flow.id == id)
        .ok_or_else(sign_in_required)?;
    flow.polling = false;
    let reply = reply?;
    match reply["error"].as_str() {
        Some("authorization_pending") => return Ok(false),
        Some("slow_down") => {
            flow.interval += Duration::from_secs(5);
            flow.next_poll = Instant::now() + flow.interval;
            return Ok(false);
        }
        _ => {}
    }
    *pending = None;
    if matches!(
        reply["error"].as_str(),
        Some("authorization_declined" | "expired_token")
    ) {
        return Err(sign_in_required());
    }
    save_session(&parse_session(&client_id, &reply, None, now())?)?;
    Ok(true)
}

async fn access_token(rejected: Option<&str>) -> AppResult<String> {
    let _guard = CREDENTIAL.lock().await;
    let session = read_session()?.ok_or_else(sign_in_required)?;
    if session.expires_at > now().saturating_add(60)
        && rejected != Some(session.access_token.as_str())
    {
        return Ok(session.access_token);
    }
    let reply = oauth_post(
        "token",
        &[
            ("client_id", &session.client_id),
            ("scope", SCOPE),
            ("grant_type", "refresh_token"),
            ("refresh_token", &session.refresh_token),
        ],
    )
    .await?;
    let updated = parse_session(
        &session.client_id,
        &reply,
        Some(&session.refresh_token),
        now(),
    )?;
    save_session(&updated)?;
    Ok(updated.access_token)
}

pub struct GitCredential {
    pub url: Url,
    pub token: String,
}

fn git_url(value: &str) -> Option<Url> {
    let mut url = Url::parse(value).ok()?;
    if url.scheme() != "https"
        || url.host_str() != Some("dev.azure.com")
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.password().is_some()
    {
        return None;
    }
    let path: Vec<_> = url.path_segments()?.collect();
    let org = match path.as_slice() {
        [org, "_git", name] if !name.is_empty() => *org,
        [org, project, "_git", name] if !project.is_empty() && !name.is_empty() => *org,
        _ => return None,
    };
    if !organization_name(org) || (!url.username().is_empty() && url.username() != org) {
        return None;
    }
    url.set_username("").ok()?;
    Some(url)
}

pub async fn clone_credential(value: &str) -> AppResult<GitCredential> {
    let url = git_url(value).ok_or_else(|| {
        AppError::Msg(
            "Use an HTTPS Azure Repos clone URL to authenticate with Microsoft Entra".into(),
        )
    })?;
    Ok(GitCredential {
        url,
        token: access_token(None).await?,
    })
}

pub async fn git_credential(path: &str) -> AppResult<Option<GitCredential>> {
    let config = crate::git::cmd::repo_git_command(path)
        .args(["config", "--local", "--get", GIT_AUTH_CONFIG])
        .output()?;
    if !config.status.success() {
        return Ok(None);
    }
    let Some(url) = git_url(String::from_utf8_lossy(&config.stdout).trim()) else {
        return Ok(None);
    };
    let remotes = crate::git::cmd::repo_git_command(path)
        .args(["remote", "-v"])
        .output()?;
    let applies = remotes.status.success()
        && String::from_utf8_lossy(&remotes.stdout)
            .lines()
            .filter_map(|line| line.split_ascii_whitespace().nth(1))
            .any(|value| git_url(value).as_ref() == Some(&url));
    if !applies || !connected()? {
        return Ok(None);
    }
    Ok(Some(GitCredential {
        url,
        token: access_token(None).await?,
    }))
}

fn authentication_rejected(response: &reqwest::Response) -> bool {
    use reqwest::{header::CONTENT_TYPE, StatusCode};

    response.status() == StatusCode::UNAUTHORIZED
        || (response.status() == StatusCode::NON_AUTHORITATIVE_INFORMATION
            && response.headers().get(CONTENT_TYPE).and_then(|value| value.to_str().ok())
                .and_then(|value| value.split(';').next())
                .is_some_and(|value| value.trim().eq_ignore_ascii_case("text/html")))
}

async fn get_response(url: Url, accept: &'static str) -> AppResult<reqwest::Response> {
    let client = client()?;
    let token = access_token(None).await?;
    get_with_refresh(&client, url, accept, token, |rejected| async move {
        access_token(Some(&rejected)).await
    }).await
}

async fn get_with_refresh<F: std::future::Future<Output = AppResult<String>>>(
    client: &Client,
    url: Url,
    accept: &'static str,
    token: String,
    refresh: impl FnOnce(String) -> F,
) -> AppResult<reqwest::Response> {
    let request = |token: &str| {
        client
            .get(url.clone())
            .bearer_auth(token)
            .header("Accept", accept)
            .send()
    };
    let request_error = |error| AppError::Msg(format!("Azure DevOps request: {error}"));
    let response = request(&token).await.map_err(request_error)?;
    if !authentication_rejected(&response) {
        return Ok(response);
    }
    drop(response);
    let updated = refresh(token).await?;
    let response = request(&updated).await.map_err(request_error)?;
    if authentication_rejected(&response) {
        return Err(sign_in_required());
    }
    Ok(response)
}

async fn get(url: Url) -> AppResult<Value> {
    super::api::decode_json(get_response(url, "application/json").await?).await
}

pub async fn organizations() -> AppResult<Vec<String>> {
    let profile = get(Url::parse(PROFILE).expect("fixed profile URL")).await?;
    let member_id = profile["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| AppError::Msg("Azure DevOps did not return a profile ID".into()))?;
    let mut url = Url::parse(ACCOUNTS).expect("fixed accounts URL");
    url.query_pairs_mut().append_pair("memberId", member_id);
    let reply = get(url).await?;
    let records = reply["value"]
        .as_array()
        .ok_or_else(|| AppError::Msg("Azure DevOps did not return an organization list".into()))?;
    let mut organizations: Vec<_> = records
        .iter()
        .filter_map(|record| record["accountName"].as_str())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect();
    organizations.sort_unstable();
    organizations.dedup();
    Ok(organizations)
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Repository {
    id: String,
    name: String,
    remote_url: String,
}

fn organization_name(organization: &str) -> bool {
    !organization.is_empty()
        && organization
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn api_url(organization: &str, path: &[&str]) -> AppResult<Url> {
    if !organization_name(organization) {
        return Err(AppError::Msg(
            "Invalid Azure DevOps organization name".into(),
        ));
    }
    let mut url = Url::parse("https://dev.azure.com/").expect("fixed repositories origin");
    url.path_segments_mut()
        .expect("fixed HTTPS origin")
        .pop_if_empty()
        .extend(std::iter::once(organization).chain(path.iter().copied()));
    url.query_pairs_mut().append_pair("api-version", "7.1");
    Ok(url)
}

pub async fn repositories(organization: &str) -> AppResult<Vec<Repository>> {
    let reply = get(api_url(organization, &["_apis", "git", "repositories"])?).await?;
    serde_json::from_value(reply["value"].clone())
        .map_err(|_| AppError::Msg("Azure DevOps did not return a repository list".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_html_sign_in_with_refreshed_credentials_once() {
        use std::{io::{BufRead, BufReader, Write}, net::TcpListener};

        for (retry_status, retry_type, accepted) in [
            ("200 OK", "application/json", true),
            ("203 Non-Authoritative Information", "text/html", false),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = Url::parse(&format!("http://{}/_apis/profile/profiles/me", listener.local_addr().unwrap())).unwrap();
            let server = std::thread::spawn(move || {
                for (token, status, content_type) in [
                    ("old", "203 Non-Authoritative Information", "text/html; charset=utf-8"),
                    ("new", retry_status, retry_type),
                ] {
                    let (mut stream, _) = listener.accept().unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                    let mut reader = BufReader::new(&stream);
                    let mut authorization = false;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break; }
                        authorization |= line.trim().eq_ignore_ascii_case(&format!("authorization: Bearer {token}"));
                    }
                    assert!(authorization);
                    write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                }
            });
            let client = Client::builder().no_proxy().timeout(Duration::from_secs(3)).build().unwrap();
            let response = tauri::async_runtime::block_on(get_with_refresh(
                &client, url, "application/json", "old".into(), |rejected| async move {
                    assert_eq!(rejected, "old");
                    Ok("new".into())
                },
            ));
            if accepted {
                assert_eq!(response.unwrap().status(), reqwest::StatusCode::OK);
            } else {
                assert_eq!(response.unwrap_err().to_string(), sign_in_required().to_string());
            }
            server.join().unwrap();
        }
    }

    #[test]
    fn normalizes_azure_repos_urls_and_rejects_other_destinations() {
        let url = git_url("https://team@dev.azure.com/team/Project%20One/_git/Repo").unwrap();
        assert_eq!(
            url.as_str(),
            "https://dev.azure.com/team/Project%20One/_git/Repo"
        );
        for invalid in [
            "https://team:secret@dev.azure.com/team/project/_git/repo",
            "https://team@dev.azure.com/other/project/_git/repo",
            "https://dev.azure.com.example/team/project/_git/repo",
            "https://dev.azure.com:8443/team/project/_git/repo",
            "http://dev.azure.com/team/project/_git/repo",
            "https://dev.azure.com/team/project/_git/repo?x=1",
            "https://dev.azure.com/team/_apis/git/repositories",
        ] {
            assert!(git_url(invalid).is_none());
        }
    }
    use serde_json::json;

    #[test]
    fn refresh_accepts_rotation_and_reports_expired_consent() {
        let reply = json!({"access_token":"new","expires_in":3600,"refresh_token":"rotated"});
        let session = parse_session("id", &reply, Some("old"), 200).unwrap();
        assert_eq!(session.refresh_token, "rotated");
        assert_eq!(session.expires_at, 3800);
        let reply = json!({"access_token":"new","expires_in":3600});
        assert_eq!(
            parse_session("id", &reply, Some("old"), 200)
                .unwrap()
                .refresh_token,
            "old"
        );
        assert!(parse_session("id", &json!({"error":"invalid_grant"}), Some("old"), 200).is_err());
    }
}
