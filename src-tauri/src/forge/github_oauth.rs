use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::async_runtime::Mutex;

use crate::error::{AppError, AppResult};

use super::{entry, require_ref, Provider, RepoRef};

const DEVICE_CODE_URL: &str = "https://github.com/login/device/code";
const TOKEN_URL: &str = "https://github.com/login/oauth/access_token";
const PREFIX: &str = "gitmage:github-oauth:";
pub static CREDENTIAL_LOCK: Mutex<()> = Mutex::const_new(());
static PENDING: Mutex<Option<Pending>> = Mutex::const_new(None);

#[derive(Deserialize, Serialize)]
struct Session {
    client_id: String,
    access_token: String,
    refresh_token: Option<String>,
    expires_at: Option<u64>,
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
    path: String,
    repo: RepoRef,
    client_id: String,
    device_code: String,
    expires: Instant,
    next_poll: Instant,
    interval: Duration,
    polling: bool,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn sign_in_required() -> AppError {
    AppError::Msg("GitHub authorization has expired or was declined. Sign in again.".into())
}

async fn post(endpoint: &str, fields: &[(&str, &str)]) -> AppResult<Value> {
    let client = crate::http::client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| AppError::Msg("Could not initialize GitHub OAuth".into()))?;
    let mut form = reqwest::Url::parse(endpoint).expect("fixed GitHub OAuth URL");
    form.query_pairs_mut().extend_pairs(fields.iter().copied());
    let response = client
        .post(endpoint)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .header(reqwest::header::ACCEPT, "application/json")
        .body(form.query().unwrap_or_default().to_owned())
        .send()
        .await
        .map_err(|_| AppError::Msg("Could not reach GitHub OAuth".into()))?;
    if !response.status().is_success() {
        return Err(AppError::Msg(format!(
            "GitHub OAuth returned HTTP {}",
            response.status()
        )));
    }
    response
        .json()
        .await
        .map_err(|_| AppError::Msg("Unexpected response from GitHub OAuth".into()))
}

fn session_from_reply(client_id: &str, reply: &Value, time: u64) -> AppResult<Session> {
    if let Some("bad_refresh_token" | "access_denied" | "expired_token" | "token_expired") =
        reply.get("error").and_then(Value::as_str)
    {
        return Err(sign_in_required());
    }
    let access_token = reply
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .ok_or_else(|| {
            AppError::Msg(
                "GitHub rejected authorization. Check the client ID and device flow configuration."
                    .into(),
            )
        })?;
    let expires_at = reply
        .get("expires_in")
        .and_then(Value::as_u64)
        .map(|seconds| time.saturating_add(seconds));
    let refresh_token = reply
        .get("refresh_token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .map(str::to_owned);
    if expires_at.is_some() && refresh_token.is_none() {
        return Err(AppError::Msg(
            "GitHub did not return a refresh token for the expiring session".into(),
        ));
    }
    Ok(Session {
        client_id: client_id.into(),
        access_token: access_token.into(),
        refresh_token,
        expires_at,
    })
}

fn save(session: &Session) -> AppResult<()> {
    let json = serde_json::to_string(session)
        .map_err(|_| AppError::Msg("Could not save GitHub OAuth session".into()))?;
    super::set_token(Provider::GitHub, &format!("{PREFIX}{json}"))
}

pub(super) fn is_oauth_credential(value: &str) -> bool {
    value.starts_with(PREFIX)
}

pub async fn git_token(path: &str) -> AppResult<Option<String>> {
    if !super::get_token(Provider::GitHub).is_some_and(|value| is_oauth_credential(&value))
        || !super::has_https_remote(path, "github.com")?
    {
        return Ok(None);
    }
    api_token(None).await
}

pub async fn api_token(rejected: Option<&str>) -> AppResult<Option<String>> {
    let _guard = CREDENTIAL_LOCK.lock().await;
    let credential = match entry(Provider::GitHub)?.get_password() {
        Ok(value) => value,
        Err(keyring::Error::NoEntry) => return Ok(None),
        Err(_) => {
            return Err(AppError::Msg(
                "Could not read the GitHub credential from the keychain".into(),
            ))
        }
    };
    let Some(value) = credential.strip_prefix(PREFIX) else {
        return Ok(rejected.is_none().then_some(credential));
    };
    let session: Session = serde_json::from_str(value).map_err(|_| sign_in_required())?;
    let usable = session
        .expires_at
        .is_none_or(|expires| expires > now().saturating_add(60));
    if usable && rejected != Some(session.access_token.as_str()) {
        return Ok(Some(session.access_token));
    }
    let refresh_token = session
        .refresh_token
        .as_deref()
        .ok_or_else(sign_in_required)?;
    let reply = post(
        TOKEN_URL,
        &[
            ("client_id", &session.client_id),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ],
    )
    .await?;
    let refreshed = session_from_reply(&session.client_id, &reply, now())?;
    save(&refreshed)?;
    Ok(Some(refreshed.access_token))
}

pub async fn begin(path: String, client_id: String) -> AppResult<DevicePrompt> {
    let repo = require_ref(&path)?;
    if repo.provider != Provider::GitHub || repo.host != "github.com" {
        return Err(AppError::Msg(
            "GitHub OAuth requires a GitHub.com repository".into(),
        ));
    }
    if client_id.is_empty()
        || client_id.len() > 128
        || !client_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        return Err(AppError::Msg("Enter the GitHub App client ID".into()));
    }
    let reply = post(DEVICE_CODE_URL, &[("client_id", &client_id)]).await?;
    let code: DeviceCode = serde_json::from_value(reply).map_err(|_| {
        AppError::Msg(
            "GitHub could not issue a device code. Check that Device Flow is enabled.".into(),
        )
    })?;
    let mut random = [0; 24];
    getrandom::fill(&mut random)
        .map_err(|_| AppError::Msg("Could not start GitHub OAuth".into()))?;
    let id = URL_SAFE_NO_PAD.encode(random);
    let now = Instant::now();
    let interval = Duration::from_secs(code.interval.clamp(1, 900));
    *PENDING.lock().await = Some(Pending {
        id: id.clone(),
        path,
        repo,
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
    if pending.as_ref().is_some_and(|flow| flow.id == id) {
        *pending = None;
    }
}

pub async fn cancel_pending() {
    *PENDING.lock().await = None;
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
    let reply = post(
        TOKEN_URL,
        &[
            ("client_id", &client_id),
            ("device_code", &device_code),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ],
    )
    .await;

    let _credentials = CREDENTIAL_LOCK.lock().await;
    let mut pending = PENDING.lock().await;
    let flow = pending
        .as_mut()
        .filter(|flow| flow.id == id)
        .ok_or_else(sign_in_required)?;
    flow.polling = false;
    let reply = reply?;
    match reply.get("error").and_then(Value::as_str) {
        Some("authorization_pending") => return Ok(false),
        Some("slow_down") => {
            flow.interval += Duration::from_secs(5);
            flow.next_poll = Instant::now() + flow.interval;
            return Ok(false);
        }
        _ => {}
    }
    let flow = pending.take().expect("checked above");
    if require_ref(&flow.path)? != flow.repo {
        return Err(AppError::Msg(
            "The repository remote changed during sign-in".into(),
        ));
    }
    save(&session_from_reply(&client_id, &reply, now())?)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn device_tokens_keep_refresh_credentials_and_expiry() {
        let reply = json!({"access_token":"access","refresh_token":"refresh","expires_in":28800});
        let session = session_from_reply("client", &reply, 10).unwrap();
        assert_eq!(session.refresh_token.as_deref(), Some("refresh"));
        assert_eq!(session.expires_at, Some(28810));
        assert!(session_from_reply("client", &json!({"error":"bad_refresh_token"}), 10).is_err());
        assert!(session_from_reply(
            "client",
            &json!({"access_token":"access","expires_in":100}),
            10
        )
        .is_err());
    }
}
