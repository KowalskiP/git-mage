use reqwest::Url;
use serde::{Deserialize, Serialize};

use super::{keychain_error, valid_id, Provider};
use crate::error::{AppError, AppResult};

#[derive(Deserialize, Serialize)]
pub struct AzureResource {
    endpoint: String,
    deployment: String,
}

#[derive(Deserialize, Serialize)]
pub(super) struct AzureCredential {
    resource: AzureResource,
    pub key: String,
}

fn normalize_endpoint(endpoint: &str) -> AppResult<Url> {
    let invalid = || {
        AppError::Msg("Enter an HTTPS Azure OpenAI or Microsoft Foundry resource endpoint".into())
    };
    let mut url = Url::parse(endpoint.trim()).map_err(|_| invalid())?;
    let host = url.host_str().ok_or_else(invalid)?;
    let resource = host
        .strip_suffix(".openai.azure.com")
        .or_else(|| host.strip_suffix(".services.ai.azure.com"));
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(url.path().trim_end_matches('/'), "" | "/openai/v1")
        || !resource.is_some_and(|name| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    {
        return Err(invalid());
    }
    url.set_path("/openai/v1/");
    Ok(url)
}

impl AzureResource {
    pub(super) fn url(&self, route: &str) -> AppResult<Url> {
        normalize_endpoint(&self.endpoint)?
            .join(route)
            .map_err(|error| AppError::Msg(format!("Invalid Azure OpenAI route: {error}")))
    }

    pub(super) fn deployment(&self) -> &str {
        &self.deployment
    }
}

pub(super) fn credential() -> AppResult<AzureCredential> {
    if let Some(credential) = super::managed::azure()? {
        return Ok(credential);
    }
    personal_credential()
}

fn personal_credential() -> AppResult<AzureCredential> {
    let raw = Provider::Azure.personal_credential()?;
    serde_json::from_str(&raw).map_err(|_| {
        AppError::Msg("Azure OpenAI configuration is invalid. Save the API key again".into())
    })
}

pub fn resource() -> AppResult<Option<AzureResource>> {
    if let Some(credential) = super::managed::azure()? {
        return Ok(Some(credential.resource));
    }
    if !super::personal_key_configured(Provider::Azure)? {
        return Ok(None);
    }
    Ok(Some(personal_credential()?.resource))
}

pub fn save(endpoint: &str, deployment: &str, key: &str) -> AppResult<()> {
    super::managed::ensure_editable(Provider::Azure)?;
    let record = AzureCredential::new(endpoint, deployment, key)?;
    let encoded = serde_json::to_string(&record)
        .map_err(|_| AppError::Msg("Could not encode Azure OpenAI credentials".into()))?;
    Provider::Azure
        .entry()?
        .set_password(&encoded)
        .map_err(keychain_error)
}

impl AzureCredential {
    pub(super) fn new(endpoint: &str, deployment: &str, key: &str) -> AppResult<Self> {
        let endpoint = normalize_endpoint(endpoint)?;
        let deployment = deployment.trim();
        let key = key.trim();
        if !valid_id(deployment) {
            return Err(AppError::Msg(
                "Enter a valid Azure OpenAI deployment name".into(),
            ));
        }
        if key.is_empty() || key.len() > 4096 || key.bytes().any(|byte| !byte.is_ascii_graphic()) {
            return Err(AppError::Msg("Enter a valid Azure OpenAI API key".into()));
        }

        // Replace the endpoint, deployment, and key together so a partial update
        // can't send a key to another resource.
        Ok(Self {
            resource: AzureResource {
                endpoint: endpoint.to_string(),
                deployment: deployment.into(),
            },
            key: key.into(),
        })
    }

    pub(super) fn resource(&self) -> &AzureResource {
        &self.resource
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restricts_the_api_key_to_one_official_azure_resource() {
        for endpoint in [
            "https://my-resource.openai.azure.com",
            "https://my-resource.services.ai.azure.com/openai/v1/",
        ] {
            let resource = AzureResource {
                endpoint: endpoint.into(),
                deployment: "team-deployment".into(),
            };
            assert!(resource
                .url("responses")
                .unwrap()
                .as_str()
                .ends_with("/openai/v1/responses"));
            let exported = serde_json::to_value(resource).unwrap();
            assert!(exported.get("key").is_none());
        }
        for endpoint in [
            "http://my-resource.openai.azure.com",
            "https://my-resource.openai.azure.com.example.com",
            "https://alice@my-resource.openai.azure.com",
            "https://my-resource.openai.azure.com:8443",
            "https://my-resource.openai.azure.com/?redirect=elsewhere",
        ] {
            assert!(normalize_endpoint(endpoint).is_err(), "{endpoint}");
        }
    }
}
