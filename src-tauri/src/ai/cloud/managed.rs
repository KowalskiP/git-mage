use std::{fs::File, io::Read, path::PathBuf};

use serde::Deserialize;

use super::{azure::AzureCredential, Provider};
use crate::error::{AppError, AppResult};

const MAX_BYTES: u64 = 64 * 1024;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    openai: Option<String>,
    azure: Option<AzurePolicy>,
    anthropic: Option<String>,
    gemini: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AzurePolicy {
    endpoint: String,
    deployment: String,
    key: String,
}

fn policy_path() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    return Some(PathBuf::from("/etc/gitmage/managed-ai.json"));
    #[cfg(target_os = "macos")]
    return Some(PathBuf::from(
        "/Library/Application Support/GitMage/managed-ai.json",
    ));
    #[cfg(target_os = "windows")]
    return std::env::var_os("ProgramData").map(|directory| {
        PathBuf::from(directory)
            .join("GitMage")
            .join("managed-ai.json")
    });
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    None
}

fn read_policy() -> AppResult<Policy> {
    let Some(path) = policy_path() else {
        return Ok(Policy::default());
    };
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Policy::default()),
        Err(error) => {
            return Err(AppError::Msg(format!(
                "Cannot read managed AI settings: {error}"
            )))
        }
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err(AppError::Msg(
            "Managed AI settings must be a regular JSON file under 64 KiB".into(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.uid() != 0 || metadata.mode() & 0o022 != 0 {
            return Err(AppError::Msg(
                "Managed AI settings must be owned by root and writable only by the owner".into(),
            ));
        }
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(AppError::Msg("Managed AI settings exceed 64 KiB".into()));
    }
    parse_policy(&bytes)
}

fn parse_policy(bytes: &[u8]) -> AppResult<Policy> {
    serde_json::from_slice(bytes)
        .map_err(|_| AppError::Msg("Managed AI settings contain invalid JSON or fields".into()))
}

impl Policy {
    fn has_key(&self, provider: Provider) -> bool {
        match provider {
            Provider::Openai => self.openai.is_some(),
            Provider::Azure => self.azure.is_some(),
            Provider::Anthropic => self.anthropic.is_some(),
            Provider::Gemini => self.gemini.is_some(),
        }
    }

    fn key(self, provider: Provider) -> AppResult<Option<String>> {
        let key = match provider {
            Provider::Openai => self.openai,
            Provider::Azure => None,
            Provider::Anthropic => self.anthropic,
            Provider::Gemini => self.gemini,
        };
        key.map(|value| {
            if value.is_empty()
                || value.len() > 4096
                || value.bytes().any(|byte| !byte.is_ascii_graphic())
            {
                return Err(AppError::Msg("The managed AI API key is invalid".into()));
            }
            Ok(value)
        })
        .transpose()
    }
}

pub(super) fn key(provider: Provider) -> AppResult<Option<String>> {
    read_policy()?.key(provider)
}

pub(super) fn azure() -> AppResult<Option<AzureCredential>> {
    read_policy()?
        .azure
        .map(|record| AzureCredential::new(&record.endpoint, &record.deployment, &record.key))
        .transpose()
}

pub(super) fn configured(provider: Provider) -> AppResult<bool> {
    Ok(read_policy()?.has_key(provider))
}

pub(super) fn ensure_editable(provider: Provider) -> AppResult<()> {
    if configured(provider)? {
        return Err(AppError::Msg(
            "This AI provider is configured by your administrator".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_keys_are_provider_specific_and_malformed_settings_hide_input() {
        let policy = parse_policy(br#"{"openai":"test-key","azure":{"endpoint":"https://demo.openai.azure.com","deployment":"team","key":"azure-key"}}"#).unwrap();
        assert!(policy.has_key(Provider::Azure));
        assert!(!policy.has_key(Provider::Gemini));
        assert_eq!(
            policy.key(Provider::Openai).unwrap().as_deref(),
            Some("test-key")
        );
        let error = parse_policy(br#"{"openai":"test-key","invalid":true}"#)
            .err()
            .unwrap()
            .to_string();
        assert!(!error.contains("test-key"));
    }
}
