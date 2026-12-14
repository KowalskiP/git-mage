use reqwest::{redirect::Policy, Client, Method, Url};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

const PROJECT_LIMIT: usize = 10_000;

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Deployment {
    #[default]
    Cloud,
    DataCenter,
}

#[derive(Deserialize, Serialize)]
struct Connection {
    site: String,
    email: String,
    token: String,
    #[serde(default)]
    deployment: Deployment,
}

#[derive(Serialize)]
pub struct JiraConnection {
    deployment: Deployment,
    site: String,
    email: String,
}

#[derive(Deserialize, Serialize)]
pub struct JiraProject {
    id: ProjectId,
    key: String,
    name: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged, into = "String")]
enum ProjectId {
    Text(String),
    Number(u64),
}

impl From<ProjectId> for String {
    fn from(id: ProjectId) -> Self {
        match id {
            ProjectId::Text(value) => value,
            ProjectId::Number(value) => value.to_string(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectPage {
    values: Vec<JiraProject>,
    start_at: usize,
    is_last: Option<bool>,
    total: Option<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JiraIssues {
    issues: Vec<JiraIssue>,
    next_page_token: Option<String>,
}

#[derive(Serialize)]
pub struct JiraIssue {
    key: String,
    summary: String,
    description: String,
    status: String,
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IssuePage {
    issues: Vec<IssueItem>,
    next_page_token: Option<String>,
    start_at: Option<usize>,
    total: Option<usize>,
}

#[derive(Deserialize)]
struct IssueItem {
    key: String,
    fields: IssueFields,
}

#[derive(Deserialize)]
struct IssueFields {
    summary: String,
    #[serde(default)]
    description: serde_json::Value,
    status: IssueStatus,
}

#[derive(Deserialize)]
struct IssueStatus {
    name: String,
}

fn entry() -> AppResult<crate::credentials::Entry> {
    crate::credentials::Entry::new("GitMage", "jira-cloud")
        .map_err(|error| AppError::Msg(format!("Jira keychain: {error}")))
}

fn stored() -> AppResult<Option<Connection>> {
    match entry()?.get_password() {
        Ok(value) => serde_json::from_str(&value)
            .map(Some)
            .map_err(|error| AppError::Msg(format!("Invalid saved Jira connection: {error}"))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(AppError::Msg(format!("Jira keychain: {error}"))),
    }
}

fn require_connection() -> AppResult<Connection> {
    stored()?.ok_or_else(|| AppError::Msg("Connect a Jira account first".into()))
}

fn site_base(input: &str, deployment: Deployment) -> AppResult<String> {
    let invalid = || {
        AppError::Msg(
            match deployment {
                Deployment::Cloud => "Enter the HTTPS origin of a Jira Cloud site on atlassian.net",
                Deployment::DataCenter => "Enter the HTTPS base URL of your Jira Data Center site",
            }
            .into(),
        )
    };
    let site = Url::parse(input.trim()).map_err(|_| invalid())?;
    if site.scheme() != "https"
        || site.host_str().is_none()
        || !site.username().is_empty()
        || site.password().is_some()
        || site.query().is_some()
        || site.fragment().is_some()
        || (deployment == Deployment::Cloud
            && (!site
                .host_str()
                .is_some_and(|host| host.ends_with(".atlassian.net"))
                || site.path() != "/"
                || site.port().is_some()))
    {
        return Err(invalid());
    }
    Ok(site.as_str().trim_end_matches('/').to_owned())
}

fn client() -> AppResult<Client> {
    crate::http::client_builder()
        .user_agent("GitMage")
        .redirect(Policy::none())
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|error| AppError::Msg(format!("Jira HTTP client: {error}")))
}

fn endpoint(connection: &Connection, path: &str) -> Url {
    Url::parse(&format!("{}{path}", connection.site)).expect("validated Jira origin and API path")
}

async fn read<T: DeserializeOwned>(
    client: &Client,
    connection: &Connection,
    method: Method,
    url: Url,
    body: Option<serde_json::Value>,
) -> AppResult<T> {
    let request = client
        .request(method, url)
        .header("Accept", "application/json");
    let mut request = match connection.deployment {
        Deployment::Cloud => request.basic_auth(&connection.email, Some(&connection.token)),
        Deployment::DataCenter => request.bearer_auth(&connection.token),
    };
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request
        .send()
        .await
        .map_err(|error| AppError::Msg(format!("Jira request: {error}")))?;
    let status = response.status();
    if !status.is_success() {
        return Err(AppError::Msg(format!("Jira returned HTTP {status}")));
    }
    response
        .json()
        .await
        .map_err(|error| AppError::Msg(format!("Jira response: {error}")))
}

pub fn connection_info() -> AppResult<Option<JiraConnection>> {
    Ok(stored()?.map(|connection| JiraConnection {
        site: connection.site,
        email: connection.email,
        deployment: connection.deployment,
    }))
}

pub async fn connect(
    site: &str,
    email: &str,
    token: &str,
    deployment: Deployment,
) -> AppResult<JiraConnection> {
    let connection = Connection {
        site: site_base(site, deployment)?,
        email: if deployment == Deployment::Cloud {
            email.trim().to_owned()
        } else {
            String::new()
        },
        deployment,
        token: token.trim().to_owned(),
    };
    if deployment == Deployment::Cloud && connection.email.is_empty() {
        return Err(AppError::Msg(
            "An Atlassian account email and Jira API token are required".into(),
        ));
    }
    if connection.token.is_empty() {
        return Err(AppError::Msg("A Jira token is required".into()));
    }
    let path = match deployment {
        Deployment::Cloud => "/rest/api/3/myself",
        Deployment::DataCenter => "/rest/api/2/myself",
    };
    let _: serde_json::Value = read(
        &client()?,
        &connection,
        Method::GET,
        endpoint(&connection, path),
        None,
    )
    .await?;
    let encoded = serde_json::to_string(&connection)
        .map_err(|error| AppError::Msg(format!("Could not encode Jira connection: {error}")))?;
    entry()?
        .set_password(&encoded)
        .map_err(|error| AppError::Msg(format!("Jira keychain: {error}")))?;
    Ok(JiraConnection {
        site: connection.site,
        email: connection.email,
        deployment: connection.deployment,
    })
}

pub fn disconnect() -> AppResult<()> {
    match entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(AppError::Msg(format!("Jira keychain: {error}"))),
    }
}

pub async fn projects() -> AppResult<Vec<JiraProject>> {
    let connection = require_connection()?;
    let client = client()?;
    if connection.deployment == Deployment::DataCenter {
        let url = endpoint(&connection, "/rest/api/2/project");
        let mut projects: Vec<JiraProject> =
            read(&client, &connection, Method::GET, url, None).await?;
        projects.truncate(PROJECT_LIMIT);
        return Ok(projects);
    }
    cloud_projects(|offset| {
        let mut url = endpoint(&connection, "/rest/api/3/project/search");
        url.query_pairs_mut()
            .append_pair("startAt", &offset.to_string())
            .append_pair("maxResults", "100")
            .append_pair("orderBy", "key");
        read(&client, &connection, Method::GET, url, None)
    }).await
}

async fn cloud_projects<F: std::future::Future<Output = AppResult<ProjectPage>>>(
    mut fetch_page: impl FnMut(usize) -> F,
) -> AppResult<Vec<JiraProject>> {
    let mut matches = Vec::new();
    let mut offset = 0;
    while matches.len() < PROJECT_LIMIT {
        let page = fetch_page(offset).await?;
        if page.start_at != offset {
            return Err(AppError::Msg(
                "Jira did not advance to the requested project page".into(),
            ));
        }
        let count = page.values.len();
        matches.extend(page.values.into_iter().take(PROJECT_LIMIT - matches.len()));
        offset += count;
        let last = page.is_last.unwrap_or_else(|| page.total.is_some_and(|total| offset >= total));
        if last || count == 0 {
            break;
        }
    }
    Ok(matches)
}

fn issue_description(value: &serde_json::Value) -> String {
    fn append(value: &serde_json::Value, output: &mut String) {
        const LIMIT: usize = 6_000;
        if output.len() >= LIMIT {
            return;
        }
        if let Some(text) = value
            .as_str()
            .or_else(|| value.get("text").and_then(serde_json::Value::as_str))
        {
            let remaining = LIMIT - output.len();
            let end = text.floor_char_boundary(text.len().min(remaining));
            output.push_str(&text[..end]);
        } else if let Some(children) = value.get("content").and_then(serde_json::Value::as_array) {
            for child in children {
                append(child, output);
            }
        }
        if output.len() < LIMIT
            && matches!(
                value.get("type").and_then(serde_json::Value::as_str),
                Some("paragraph" | "heading" | "listItem" | "codeBlock" | "hardBreak")
            )
        {
            output.push('\n');
        }
    }

    let mut output = String::new();
    append(value, &mut output);
    output.trim_end().to_owned()
}

pub async fn issues(project: &str, next_page_token: Option<String>) -> AppResult<JiraIssues> {
    if project.is_empty() || !project.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(AppError::Msg("Select a Jira project first".into()));
    }
    let connection = require_connection()?;
    let mut body = serde_json::json!({
        "jql": format!("project = {project} AND statusCategory != Done ORDER BY updated DESC"),
        "fields": ["summary", "status", "description"],
        "maxResults": 50,
    });
    let (path, offset) = match connection.deployment {
        Deployment::Cloud => {
            if let Some(token) = next_page_token {
                body["nextPageToken"] = token.into();
            }
            ("/rest/api/3/search/jql", None)
        }
        Deployment::DataCenter => {
            let offset = next_page_token
                .as_deref()
                .unwrap_or("0")
                .parse::<usize>()
                .map_err(|_| AppError::Msg("Invalid Jira issue page offset".into()))?;
            body["startAt"] = offset.into();
            ("/rest/api/2/search", Some(offset))
        }
    };
    let url = endpoint(&connection, path);
    let page: IssuePage = read(&client()?, &connection, Method::POST, url, Some(body)).await?;
    let next_page_token = match offset {
        Some(offset) => data_center_next_page(&page, offset)?,
        None => page.next_page_token.clone(),
    };
    let issues = page
        .issues
        .into_iter()
        .map(|item| JiraIssue {
            url: format!("{}/browse/{}", connection.site, item.key),
            key: item.key,
            summary: item.fields.summary,
            description: issue_description(&item.fields.description),
            status: item.fields.status.name,
        })
        .collect();
    Ok(JiraIssues {
        issues,
        next_page_token,
    })
}

fn data_center_next_page(page: &IssuePage, offset: usize) -> AppResult<Option<String>> {
    let (Some(start_at), Some(total)) = (page.start_at, page.total) else {
        return Err(AppError::Msg(
            "Jira did not return issue pagination metadata".into(),
        ));
    };
    if start_at != offset {
        return Err(AppError::Msg(
            "Jira did not advance to the requested issue page".into(),
        ));
    }
    let next = offset.saturating_add(page.issues.len());
    Ok((next > offset && next < total).then(|| next.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_projects_follow_short_pages_and_enforce_the_ten_thousand_limit() {
        let mut requested = Vec::new();
        let projects = tauri::async_runtime::block_on(cloud_projects(|offset| {
            requested.push(offset);
            let count = if offset == 0 { 37 } else { 100 };
            let values = (offset..offset + count).map(|id| JiraProject {
                id: ProjectId::Number(id as u64),
                key: format!("P{id}"),
                name: format!("Project {id}"),
            }).collect();
            std::future::ready(Ok(ProjectPage { values, start_at: offset, is_last: Some(false), total: None }))
        })).unwrap();
        assert_eq!(&requested[..3], &[0, 37, 137]);
        assert_eq!(requested.last(), Some(&9937));
        assert_eq!(projects.len(), 10_000);
        assert_eq!(projects.last().unwrap().key, "P9999");
    }

    #[test]
    fn cloud_projects_accept_missing_last_flag_and_empty_pages() {
        for total in [Some(1), None] {
            let mut offsets = Vec::new();
            let projects = tauri::async_runtime::block_on(cloud_projects(|offset| {
                offsets.push(offset);
                let body = if offset == 0 {
                    serde_json::json!({"startAt": 0, "total": total, "values": [{"id":"1","key":"APP","name":"App"}]})
                } else {
                    serde_json::json!({"startAt": 1, "values": []})
                };
                std::future::ready(Ok(serde_json::from_value(body).unwrap()))
            })).unwrap();
            assert_eq!(projects.len(), 1);
            assert_eq!(offsets, if total.is_some() { vec![0] } else { vec![0, 1] });
        }
    }

    #[test]
    fn keeps_cloud_credentials_compatible_and_accepts_data_center_context_path() {
        let saved: Connection = serde_json::from_str(
            r#"{"site":"https://demo.atlassian.net","email":"a@example.net","token":"token"}"#,
        )
        .unwrap();
        assert!(saved.deployment == Deployment::Cloud);
        assert!(site_base("https://demo.atlassian.net/jira", Deployment::Cloud).is_err());
        assert_eq!(
            site_base(
                "https://jira.example.net:8443/jira/",
                Deployment::DataCenter
            )
            .unwrap(),
            "https://jira.example.net:8443/jira"
        );
        assert!(site_base("https://user@jira.example.net/jira", Deployment::DataCenter).is_err());
    }

    #[test]
    fn decodes_data_center_projects_and_advances_by_returned_issue_count() {
        let project: JiraProject =
            serde_json::from_str(r#"{"id":123,"key":"APP","name":"App"}"#).unwrap();
        assert_eq!(serde_json::to_value(project).unwrap()["id"], "123");

        let page: IssuePage = serde_json::from_str(
            r#"{"startAt":4,"total":6,"issues":[{"key":"APP-1","fields":{"summary":"Task","status":{"name":"Open"}}}]}"#,
        ).unwrap();
        assert_eq!(
            data_center_next_page(&page, 4).unwrap().as_deref(),
            Some("5")
        );
        assert!(data_center_next_page(&page, 5).is_err());
        let last = IssuePage {
            start_at: Some(5),
            ..page
        };
        assert_eq!(data_center_next_page(&last, 5).unwrap(), None);
    }
}
