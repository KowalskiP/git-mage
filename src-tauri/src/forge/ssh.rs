use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};

use crate::error::{AppError, AppResult};
use crate::git::cmd::HideConsole;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshKey {
    private_path: String,
    public_key: String,
    fingerprint: String,
}

fn keygen(arguments: &[&std::ffi::OsStr]) -> AppResult<String> {
    let output = Command::new("ssh-keygen")
        .hide_console()
        .args(arguments)
        .output()
        .map_err(|error| AppError::Msg(format!("Could not run OpenSSH ssh-keygen: {error}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let details = stderr.trim();
        return Err(AppError::Msg(if details.is_empty() {
            format!("OpenSSH ssh-keygen failed ({})", output.status)
        } else {
            format!("OpenSSH ssh-keygen failed: {details}")
        }));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub fn generate(root: &Path) -> AppResult<SshKey> {
    let keys = root.join("ssh-keys");
    std::fs::create_dir_all(&keys)?;
    let directory = tempfile::Builder::new()
        .prefix("github-")
        .tempdir_in(&keys)?;
    let private = directory.path().join("id_rsa");
    let public = directory.path().join("id_rsa.pub");
    use std::ffi::OsStr;
    keygen(&[
        OsStr::new("-q"),
        OsStr::new("-t"),
        OsStr::new("rsa"),
        OsStr::new("-b"),
        OsStr::new("4096"),
        OsStr::new("-N"),
        OsStr::new(""),
        OsStr::new("-C"),
        OsStr::new("GitMage"),
        OsStr::new("-f"),
        private.as_os_str(),
    ])?;
    let details = keygen(&[OsStr::new("-lf"), public.as_os_str()])?;
    let mut parts = details.split_whitespace();
    let fingerprint = match (parts.next(), parts.next()) {
        (Some("4096"), Some(value)) => value.to_owned(),
        _ => {
            return Err(AppError::Msg(
                "Generated key failed RSA-4096 verification".into(),
            ))
        }
    };
    let public_key = std::fs::read_to_string(public)?.trim().to_owned();
    let private_path = private
        .to_str()
        .ok_or_else(|| AppError::Msg("The SSH key directory is not a UTF-8 path".into()))?
        .to_owned();
    let _ = directory.keep();
    Ok(SshKey {
        private_path,
        public_key,
        fingerprint,
    })
}

fn github_error(status: reqwest::StatusCode, value: &Value) -> AppError {
    let message = value
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("Request failed");
    let details = value
        .get("errors")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(5)
        .filter_map(|error| {
            let bounded = |text: &str| text.chars().take(240).collect::<String>();
            if let Some(message) = error.as_str().or_else(|| error.get("message").and_then(Value::as_str)) {
                return Some(bounded(message));
            }
            let code = error.get("code").and_then(Value::as_str)?;
            Some(match error.get("field").and_then(Value::as_str) {
                Some(field) => format!("{}: {}", bounded(field), bounded(code)),
                None => bounded(code),
            })
        })
        .collect::<Vec<_>>();
    let mut text = format!(
        "GitHub SSH keys ({status}): {}",
        message.chars().take(300).collect::<String>()
    );
    if !details.is_empty() {
        text.push_str(" — ");
        text.push_str(&details.join(", "));
    }
    if status.as_u16() == 403 {
        text.push_str(
            " Check the token's Git SSH keys write permission or write:public_key scope.",
        );
    }
    AppError::Msg(text)
}

pub async fn upload(token: &str, title: &str, public_key: &str) -> AppResult<()> {
    let title = title.trim();
    let public_key = public_key.trim();
    let mut fields = public_key.split_ascii_whitespace();
    if title.is_empty() || title.chars().count() > 100 || title.chars().any(char::is_control) {
        return Err(AppError::Msg(
            "Enter a key title of up to 100 characters".into(),
        ));
    }
    if public_key.contains(['\n', '\r', '\0'])
        || public_key.len() > 2_048
        || fields.next() != Some("ssh-rsa")
        || !fields.next().is_some_and(|field| {
            !field.is_empty()
                && field
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
        })
    {
        return Err(AppError::Msg("Expected an OpenSSH RSA public key".into()));
    }

    let response = crate::http::client_builder()
        .user_agent("GitMage")
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| AppError::Msg(format!("GitHub HTTP client: {error}")))?
        .post("https://api.github.com/user/keys")
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .json(&json!({ "title": title, "key": public_key }))
        .send()
        .await
        .map_err(|error| AppError::Msg(format!("GitHub SSH key request: {error}")))?;
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(AppError::ForgeUnauthorized);
    }
    if status != reqwest::StatusCode::CREATED {
        let value: Value = response.json().await.unwrap_or_default();
        return Err(github_error(status, &value));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_github_validation_details() {
        let response = json!({"message":"Validation Failed","errors":[{"field":"key","message":"key is already in use"},{"field":"title","code":"invalid"}]});
        let error = github_error(reqwest::StatusCode::UNPROCESSABLE_ENTITY, &response).to_string();
        assert!(error.contains("key is already in use"));
        assert!(error.contains("title: invalid"));
    }

    #[cfg(unix)]
    #[test]
    fn generates_a_private_rsa_4096_key_pair_in_an_isolated_directory() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let key = generate(temp.path()).unwrap();
        assert!(key.public_key.starts_with("ssh-rsa "));
        assert!(key.fingerprint.starts_with("SHA256:"));
        assert_eq!(
            std::fs::metadata(&key.private_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
    }
}
