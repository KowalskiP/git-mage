use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::error::{AppError, AppResult};

pub const HOOK_ARGUMENT: &str = "--agent-permission-hook";
pub const COPILOT_HOOK_ARGUMENT: &str = "--copilot-permission-hook";
pub const NOTICE_ARGUMENT: &str = "--agent-prompt-notice";
pub const DIRECTORY_ENV: &str = "GITMAGE_PERMISSION_DIRECTORY";
pub const KEY_ENV: &str = "GITMAGE_PERMISSION_PUBLIC_KEY";
const INPUT_LIMIT: u64 = 128 * 1024;
const WAIT: Duration = Duration::from_secs(90);

#[derive(Deserialize, Serialize)]
struct HookInput {
    #[serde(alias = "toolName")]
    tool_name: String,
    #[serde(alias = "toolInput")]
    tool_input: Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionRequest {
    session_id: String,
    id: String,
    tool_name: String,
    tool_input: Value,
    fingerprint: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct CopilotNotice {
    notification_type: String,
    message: String,
}

const NOTICE_FILE: &str = "copilot-notice.json";

fn save_copilot_notice(directory: &Path, input: impl Read) -> Option<()> {
    let notice: CopilotNotice = serde_json::from_reader(input.take(INPUT_LIMIT)).ok()?;
    if !matches!(
        notice.notification_type.as_str(),
        "permission_prompt" | "elicitation_dialog"
    ) || notice.message.trim().is_empty()
    {
        return None;
    }
    let mut file = tempfile::NamedTempFile::new_in(directory).ok()?;
    serde_json::to_writer(&mut file, &notice).ok()?;
    file.persist(directory.join(NOTICE_FILE)).ok()?;
    Some(())
}

pub fn run_notice_hook() {
    if let Some(directory) = std::env::var_os(DIRECTORY_ENV).map(PathBuf::from) {
        let _ = std::fs::remove_file(directory.join(NOTICE_FILE));
        save_copilot_notice(&directory, std::io::stdin().lock());
    }
}

pub fn copilot_notice(directory: &Path, session_id: &str) -> Option<PermissionRequest> {
    let file = std::fs::File::open(directory.join(NOTICE_FILE)).ok()?;
    let notice: CopilotNotice = serde_json::from_reader(file.take(INPUT_LIMIT)).ok()?;
    let tool_name = if notice.notification_type == "permission_prompt" {
        "Copilot CLI"
    } else {
        "Copilot CLI · Input required"
    };
    Some(PermissionRequest {
        session_id: session_id.into(),
        id: "copilot-notice".into(),
        tool_name: tool_name.into(),
        tool_input: Value::String(notice.message),
        fingerprint: None,
    })
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn signing_key() -> AppResult<Ed25519KeyPair> {
    let bytes = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
        .map_err(|_| AppError::Msg("Could not initialize agent permission signing".into()))?;
    Ed25519KeyPair::from_pkcs8(bytes.as_ref())
        .map_err(|_| AppError::Msg("Could not initialize agent permission signing".into()))
}

pub fn public_key(key: &Ed25519KeyPair) -> String {
    URL_SAFE_NO_PAD.encode(key.public_key().as_ref())
}

fn fingerprint(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(bytes))
}

fn read_request(path: &Path) -> Option<(HookInput, String)> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(INPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > INPUT_LIMIT {
        return None;
    }
    Some((serde_json::from_slice(&bytes).ok()?, fingerprint(&bytes)))
}

fn read_decision(directory: &Path, id: &str, fingerprint: &str, key: &[u8]) -> Option<String> {
    let mut payload = String::new();
    std::fs::File::open(directory.join(format!("{id}.decision")))
        .ok()?
        .take(256)
        .read_to_string(&mut payload)
        .ok()?;
    let (decision, signature) = payload.split_once('\n')?;
    let signature = URL_SAFE_NO_PAD.decode(signature).ok()?;
    let message = format!("{id}:{fingerprint}:{decision}");
    UnparsedPublicKey::new(&ED25519, key)
        .verify(message.as_bytes(), &signature)
        .ok()?;
    Some(decision.into())
}

pub fn pending(directory: &Path, session_id: &str, key: &Ed25519KeyPair) -> Vec<PermissionRequest> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let id = path.file_stem()?.to_str()?;
            if path.extension()?.to_str()? != "request" || !valid_id(id) {
                return None;
            }
            let (input, fingerprint) = read_request(&path)?;
            if read_decision(directory, id, &fingerprint, key.public_key().as_ref()).is_some() {
                return None;
            }
            Some(PermissionRequest {
                session_id: session_id.to_string(),
                id: id.into(),
                tool_name: input.tool_name,
                tool_input: input.tool_input,
                fingerprint: Some(fingerprint),
            })
        })
        .collect()
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum PermissionDecision {
    Allow,
    Deny,
    Dismiss,
}

impl PermissionDecision {
    fn token(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
            Self::Dismiss => "dismiss",
        }
    }
}

pub fn respond(
    directory: &Path,
    id: &str,
    expected: &str,
    decision: PermissionDecision,
    key: &Ed25519KeyPair,
) -> AppResult<()> {
    if !valid_id(id)
        || read_request(&directory.join(format!("{id}.request")))
            .is_none_or(|(_, fingerprint)| fingerprint != expected)
        || read_decision(directory, id, expected, key.public_key().as_ref()).is_some()
    {
        return Err(AppError::Msg(
            "This permission request is no longer active".into(),
        ));
    }
    let path = directory.join(format!("{id}.decision"));
    let token = decision.token();
    let signature = key.sign(format!("{id}:{expected}:{token}").as_bytes());
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    write!(
        file,
        "{token}\n{}",
        URL_SAFE_NO_PAD.encode(signature.as_ref())
    )?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn hook_response(decision: &str) -> Option<Value> {
    if !matches!(decision, "allow" | "deny") {
        return None;
    }
    Some(json!({
        "hookSpecificOutput": {
            "hookEventName": "PermissionRequest",
            "decision": { "behavior": decision }
        }
    }))
}

pub fn run_hook(copilot: bool) {
    let Some(directory) = std::env::var_os(DIRECTORY_ENV).map(PathBuf::from) else {
        return;
    };
    let Some(key) = std::env::var(KEY_ENV)
        .ok()
        .and_then(|value| URL_SAFE_NO_PAD.decode(value).ok())
    else {
        return;
    };
    if let Some(response) = await_decision(&directory, std::io::stdin().lock(), WAIT, &key, copilot)
    {
        println!("{response}");
    }
}

fn await_decision(
    directory: &Path,
    input: impl Read,
    wait: Duration,
    key: &[u8],
    copilot: bool,
) -> Option<Value> {
    let request: HookInput = serde_json::from_reader(input.take(INPUT_LIMIT)).ok()?;
    if copilot {
        let _ = std::fs::remove_file(directory.join(NOTICE_FILE));
        if request.tool_input.get("requestSandboxBypass") == Some(&Value::Bool(true)) {
            return None;
        }
    }
    let mut random = [0; 16];
    getrandom::fill(&mut random).ok()?;
    let id = random
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let request_path = directory.join(format!("{id}.request"));
    let decision_path = directory.join(format!("{id}.decision"));
    let mut file = tempfile::NamedTempFile::new_in(directory).ok()?;
    let bytes = serde_json::to_vec(&request).ok()?;
    let fingerprint = fingerprint(&bytes);
    file.write_all(&bytes).ok()?;
    file.persist_noclobber(&request_path).ok()?;
    let deadline = Instant::now() + wait;
    let mut response = None;
    while Instant::now() < deadline {
        if let Some(decision) = read_decision(directory, &id, &fingerprint, key) {
            if matches!(decision.as_str(), "allow" | "deny" | "dismiss") {
                response = if copilot && matches!(decision.as_str(), "allow" | "deny") {
                    Some(json!({ "behavior": decision }))
                } else {
                    hook_response(&decision)
                };
                break;
            }
        }
        if !request_path.is_file() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = std::fs::remove_file(request_path);
    let _ = std::fs::remove_file(decision_path);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_matching_explicit_decision_reaches_the_waiting_hook() {
        let input = br#"{"tool_name":"Bash","tool_input":{"command":"git status"}}"#;
        assert_signed_denial(
            input,
            false,
            json!({
                "hookSpecificOutput": {
                    "hookEventName": "PermissionRequest",
                    "decision": {"behavior":"deny"}
                }
            }),
        );
        assert!(hook_response("dismiss").is_none());
    }

    #[test]
    fn copilot_uses_native_hook_responses_and_defers_sandbox_escape() {
        let input = br#"{"toolName":"bash","toolInput":{"command":"git status"}}"#;
        assert_signed_denial(input, true, json!({"behavior":"deny"}));

        let fixture = tempfile::tempdir().unwrap();
        let key = signing_key().unwrap();
        let bypass = br#"{"toolName":"bash","toolInput":{"requestSandboxBypass":true}}"#;
        assert!(await_decision(
            fixture.path(),
            bypass.as_slice(),
            Duration::from_secs(3),
            key.public_key().as_ref(),
            true,
        )
        .is_none());
        assert!(pending(fixture.path(), "session", &key).is_empty());
    }

    fn assert_signed_denial(input: &[u8], copilot: bool, expected: Value) {
        let fixture = tempfile::tempdir().unwrap();
        let directory = fixture.path();
        let key = signing_key().unwrap();
        std::thread::scope(|scope| {
            let hook = scope.spawn(|| {
                await_decision(
                    directory,
                    input,
                    Duration::from_secs(30),
                    key.public_key().as_ref(),
                    copilot,
                )
            });
            let deadline = Instant::now() + Duration::from_secs(15);
            let request = loop {
                if let Some(request) = pending(directory, "session", &key).pop() {
                    break request;
                }
                assert!(Instant::now() < deadline, "permission hook did not publish its request");
                std::thread::sleep(Duration::from_millis(10));
            };
            assert!(respond(
                directory,
                "../wrong",
                request.fingerprint.as_deref().unwrap(),
                PermissionDecision::Allow,
                &key
            )
            .is_err());
            assert_eq!(request.tool_input["command"], "git status");
            std::fs::write(directory.join(format!("{}.decision", request.id)), "allow").unwrap();
            assert!(respond(
                directory,
                &request.id,
                "wrong-fingerprint",
                PermissionDecision::Allow,
                &key
            )
            .is_err());
            respond(
                directory,
                &request.id,
                request.fingerprint.as_deref().unwrap(),
                PermissionDecision::Deny,
                &key,
            )
            .unwrap();
            assert_eq!(hook.join().unwrap().unwrap(), expected);
            assert!(pending(directory, "session", &key).is_empty());
        });
    }

    #[test]
    fn copilot_notice_surfaces_the_message_without_a_signable_request() {
        let fixture = tempfile::tempdir().unwrap();
        let directory = fixture.path();
        let input = br#"{"notification_type":"permission_prompt","message":"Approve reading the workspace?"}"#;
        save_copilot_notice(directory, input.as_slice()).unwrap();
        let notice = copilot_notice(directory, "copilot-session").unwrap();
        assert_eq!(notice.session_id, "copilot-session");
        assert_eq!(notice.tool_input, "Approve reading the workspace?");
        assert!(notice.fingerprint.is_none());
    }
}
