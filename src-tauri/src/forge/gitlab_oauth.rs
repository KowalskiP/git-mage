use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::async_runtime::Mutex;

use crate::error::{AppError, AppResult};

use super::{entry, Provider};

pub const REDIRECT: &str = "http://127.0.0.1:43879/oauth/callback";
pub static CREDENTIAL_LOCK: Mutex<()> = Mutex::const_new(());
const PREFIX: &str = "gitmage:gitlab-oauth:";
const TOKEN_URL: &str = "https://gitlab.com/oauth/token";

#[derive(Deserialize, Serialize)]
struct Session {
    client_id: String,
    access_token: String,
    refresh_token: String,
    expires_at: u64,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn random_token() -> AppResult<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)
        .map_err(|_| AppError::Msg("Could not generate OAuth state".into()))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn authorization_url(client_id: &str, state: &str, verifier: &str) -> Url {
    let mut url = Url::parse("https://gitlab.com/oauth/authorize").expect("fixed GitLab URL");
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
    url.query_pairs_mut().extend_pairs([
        ("client_id", client_id),
        ("redirect_uri", REDIRECT),
        ("response_type", "code"),
        ("state", state),
        ("scope", "api"),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    url
}

async fn exchange(client_id: &str, grant: &[(&str, &str)]) -> AppResult<Session> {
    exchange_at(TOKEN_URL, client_id, grant).await
}

async fn exchange_at(
    endpoint: &str,
    client_id: &str,
    grant: &[(&str, &str)],
) -> AppResult<Session> {
    let client = crate::http::client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| AppError::Msg("Could not initialize GitLab OAuth".into()))?;
    let mut form = Url::parse(TOKEN_URL).expect("fixed GitLab URL");
    form.query_pairs_mut()
        .extend_pairs([("client_id", client_id), ("redirect_uri", REDIRECT)])
        .extend_pairs(grant.iter().copied());
    let response = client
        .post(endpoint)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(form.query().unwrap_or_default().to_owned())
        .send()
        .await
        .map_err(|_| AppError::Msg("Could not reach GitLab to authorize the connection".into()))?;
    if !response.status().is_success() {
        return Err(AppError::Msg(
            if response.status().is_client_error() {
                "GitLab rejected the OAuth request. Sign in again to reconnect."
            } else {
                "GitLab OAuth is temporarily unavailable."
            }
            .into(),
        ));
    }
    let tokens: TokenResponse = response
        .json()
        .await
        .map_err(|_| AppError::Msg("GitLab returned an incomplete OAuth session".into()))?;
    if tokens.access_token.is_empty() || tokens.refresh_token.is_empty() || tokens.expires_in == 0 {
        return Err(AppError::Msg(
            "GitLab returned an incomplete OAuth session".into(),
        ));
    }
    Ok(Session {
        client_id: client_id.into(),
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
        expires_at: now().saturating_add(tokens.expires_in),
    })
}

fn save(session: &Session) -> AppResult<()> {
    let serialized = serde_json::to_string(session)
        .map_err(|_| AppError::Msg("Could not save the GitLab OAuth session".into()))?;
    super::set_token(Provider::GitLab, &format!("{PREFIX}{serialized}"))
}

pub async fn api_token() -> AppResult<Option<String>> {
    active_token(false, None).await
}

pub async fn recover_api_token(rejected: &str) -> AppResult<Option<String>> {
    active_token(true, Some(rejected)).await
}

pub async fn git_token(path: &str) -> AppResult<Option<String>> {
    if !super::has_https_remote(path, "gitlab.com")? {
        return Ok(None);
    }
    if !super::get_token(Provider::GitLab).is_some_and(|value| is_oauth_credential(&value)) {
        return Ok(None);
    }
    active_token(true, None).await
}

pub(super) fn is_oauth_credential(value: &str) -> bool {
    value.starts_with(PREFIX)
}

fn can_use_cached_token(session: &Session, rejected: Option<&str>, time: u64) -> bool {
    session.expires_at > time.saturating_add(60) && rejected != Some(session.access_token.as_str())
}

async fn active_token(oauth_only: bool, rejected: Option<&str>) -> AppResult<Option<String>> {
    let _guard = CREDENTIAL_LOCK.lock().await;
    let credential = match entry(Provider::GitLab)?.get_password() {
        Ok(value) => value,
        Err(keyring::Error::NoEntry) => return Ok(None),
        Err(_) => {
            return Err(AppError::Msg(
                "Could not read the GitLab credential from the keychain".into(),
            ))
        }
    };
    let Some(value) = credential.strip_prefix(PREFIX) else {
        return Ok((!oauth_only).then_some(credential));
    };
    let session: Session = serde_json::from_str(value)
        .map_err(|_| AppError::Msg("The GitLab OAuth session is invalid. Sign in again.".into()))?;
    if can_use_cached_token(&session, rejected, now()) {
        return Ok(Some(session.access_token));
    }
    let refreshed = exchange(
        &session.client_id,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &session.refresh_token),
        ],
    )
    .await?;
    save(&refreshed)?;
    Ok(Some(refreshed.access_token))
}

#[derive(Debug, PartialEq, Eq)]
enum Callback {
    Code(String),
    Declined,
    Failed,
}

fn parse_callback(request: &str, state: &str) -> Option<Callback> {
    let mut words = request.split_ascii_whitespace();
    if words.next()? != "GET" {
        return None;
    }
    let resource = words.next()?.strip_prefix("/oauth/callback?")?;
    let url = Url::parse(&format!("{REDIRECT}?{resource}")).ok()?;
    let pairs = url.query_pairs().collect::<Vec<_>>();
    let unique = |name| {
        let mut values = pairs
            .iter()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.as_ref());
        let first = values.next();
        values.next().is_none().then_some(first)
    };
    if unique("state")? != Some(state) {
        return None;
    }
    match (unique("code")?, unique("error")?) {
        (Some(code), None) if !code.is_empty() => Some(Callback::Code(code.to_owned())),
        (None, Some("access_denied")) => Some(Callback::Declined),
        (None, Some(_)) => Some(Callback::Failed),
        _ => None,
    }
}

fn read_callback(stream: &mut TcpStream, state: &str) -> Option<Callback> {
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .ok()?;
    let mut request = String::new();
    let mut input = BufReader::new(&mut *stream).take(8192);
    input.read_line(&mut request).ok()?;
    // Drain headers before responding, so the browser receives the response.
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).ok()? == 0 || line == "\r\n" {
            break;
        }
    }
    let callback = parse_callback(&request, state);
    let (status, message) = match &callback {
        Some(Callback::Code(_)) => ("200 OK", "Return to GitMage to finish connecting."),
        Some(Callback::Declined) => (
            "200 OK",
            "GitLab sign-in was declined. You can close this tab.",
        ),
        Some(Callback::Failed) => (
            "400 Bad Request",
            "GitLab could not authorize this request. Return to GitMage to try again.",
        ),
        None => ("400 Bad Request", "GitMage could not verify this callback."),
    };
    let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{message}", message.len());
    callback
}

pub async fn connect(client_id: String, path: String) -> AppResult<()> {
    if client_id.is_empty()
        || client_id.len() > 128
        || !client_id.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return Err(AppError::Msg("Enter the GitLab application ID".into()));
    }
    let initial = super::require_ref(&path)?;
    if initial.provider != Provider::GitLab || initial.host != "gitlab.com" {
        return Err(AppError::Msg(
            "GitLab OAuth requires a GitLab.com repository".into(),
        ));
    }
    let listener = TcpListener::bind("127.0.0.1:43879").map_err(|_| {
        AppError::Msg("GitLab sign-in could not open the local callback port".into())
    })?;
    listener.set_nonblocking(true)?;
    let state = random_token()?;
    let verifier = random_token()?;
    crate::ipc::commands::open_external(authorization_url(&client_id, &state, &verifier).into())
        .await?;
    let code = tauri::async_runtime::spawn_blocking(move || {
        let deadline = Instant::now() + Duration::from_secs(180);
        while Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => match read_callback(&mut stream, &state) {
                    Some(Callback::Code(code)) => return Ok(code),
                    Some(Callback::Declined) => {
                        return Err(AppError::Msg("GitLab sign-in was declined".into()));
                    }
                    Some(Callback::Failed) => {
                        return Err(AppError::Msg(
                            "GitLab could not authorize the request".into(),
                        ));
                    }
                    None => {}
                },
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(error) => return Err(AppError::Io(error)),
            }
        }
        Err(AppError::Msg("GitLab sign-in timed out".into()))
    })
    .await
    .map_err(|_| AppError::Msg("GitLab sign-in was interrupted".into()))??;
    let session = exchange(
        &client_id,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", &verifier),
        ],
    )
    .await?;
    let _guard = CREDENTIAL_LOCK.lock().await;
    let current = super::require_ref(&path)?;
    if current.provider != initial.provider
        || current.host != initial.host
        || current.owner != initial.owner
        || current.repo != initial.repo
    {
        return Err(AppError::Msg(
            "The repository remote changed during sign-in".into(),
        ));
    }
    save(&session)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refreshes_a_rejected_token_even_before_expiry_but_reuses_a_rotated_token() {
        let session = Session {
            client_id: "client".into(),
            access_token: "current".into(),
            refresh_token: "refresh".into(),
            expires_at: 300,
        };
        assert!(can_use_cached_token(&session, None, 100));
        assert!(!can_use_cached_token(&session, Some("current"), 100));
        assert!(can_use_cached_token(&session, Some("previous"), 100));
        assert!(!can_use_cached_token(&session, Some("previous"), 240));
    }

    #[test]
    fn refresh_submits_the_existing_refresh_token_and_accepts_its_replacement() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/oauth/token", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with("POST /oauth/token "));
            let mut length = 0;
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let body = String::from_utf8(body).unwrap();
            assert!(body.contains("grant_type=refresh_token"));
            assert!(body.contains("refresh_token=old%2Btoken"));
            assert!(body.contains("client_id=client"));
            let response =
                r#"{"access_token":"new-access","refresh_token":"new-refresh","expires_in":7200}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
        });
        let session = tauri::async_runtime::block_on(exchange_at(
            &endpoint,
            "client",
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", "old+token"),
            ],
        ))
        .unwrap();
        server.join().unwrap();
        assert_eq!(session.access_token, "new-access");
        assert_eq!(session.refresh_token, "new-refresh");
        assert!(session.expires_at > now() + 60);
    }

    #[test]
    fn generates_the_pkce_challenge_and_binds_the_callback_to_state() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let url = authorization_url("client", "expected", verifier);
        assert!(url.query_pairs().any(|(name, value)| {
            name == "code_challenge" && value == "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        }));
        assert_eq!(
            parse_callback(
                "GET /oauth/callback?state=expected&code=sample%2Bcode HTTP/1.1",
                "expected"
            ),
            Some(Callback::Code("sample+code".to_owned()))
        );
        assert_eq!(
            parse_callback(
                "GET /oauth/callback?state=wrong&code=x HTTP/1.1",
                "expected"
            ),
            None
        );
        assert_eq!(
            parse_callback("GET /other?state=expected&code=x HTTP/1.1", "expected"),
            None
        );
    }

    #[test]
    fn handles_a_verified_denial_but_ignores_ambiguous_callbacks() {
        assert_eq!(
            parse_callback(
                "GET /oauth/callback?state=expected&error=access_denied HTTP/1.1",
                "expected"
            ),
            Some(Callback::Declined)
        );
        assert_eq!(
            parse_callback(
                "GET /oauth/callback?state=expected&state=wrong&error=access_denied HTTP/1.1",
                "expected"
            ),
            None
        );
        assert_eq!(
            parse_callback(
                "GET /oauth/callback?state=expected&code=x&error=access_denied HTTP/1.1",
                "expected"
            ),
            None
        );
    }
}
