use super::types::{GhLabel, GhPull, GhUser};
use crate::error::{AppError, AppResult};
use crate::refs::{PrRef, RepoRef};
use serde::de::DeserializeOwned;
use serde::Deserialize;

const BASE: &str = "https://api.github.com";
const API_VERSION: &str = "2022-11-28";

pub enum Fetched<T> {
    /// 304 to an If-None-Match: same as last time, and free of rate limit.
    NotModified,
    Fresh { data: T, etag: Option<String> },
}

#[derive(Deserialize)]
struct ErrorBody {
    #[serde(default)]
    message: Option<String>,
}

fn header<'a>(r: &'a reqwest::Response, name: &str) -> Option<&'a str> {
    r.headers().get(name).and_then(|v| v.to_str().ok())
}

async fn get<T: DeserializeOwned>(
    http: &reqwest::Client,
    token: &str,
    path: &str,
    etag: Option<&str>,
) -> AppResult<Fetched<T>> {
    let mut req = http
        .get(format!("{BASE}{path}"))
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", API_VERSION);
    if let Some(e) = etag {
        req = req.header("If-None-Match", e);
    }

    let resp = req.send().await?;
    let status = resp.status();
    if status.as_u16() == 304 {
        return Ok(Fetched::NotModified);
    }

    let etag = header(&resp, "etag").map(str::to_owned);
    let remaining = header(&resp, "x-ratelimit-remaining").and_then(|v| v.parse::<u64>().ok());
    let reset = header(&resp, "x-ratelimit-reset").and_then(|v| v.parse::<i64>().ok());
    let text = resp.text().await?;

    if !status.is_success() {
        let code = status.as_u16();
        let message = if (code == 403 || code == 429) && remaining == Some(0) {
            let at = reset
                .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
                .unwrap_or_else(|| "?".into());
            format!("limite di richieste esaurito, si libera alle {at}")
        } else {
            serde_json::from_str::<ErrorBody>(&text)
                .ok()
                .and_then(|b| b.message)
                .unwrap_or_else(|| status.canonical_reason().unwrap_or("errore").to_string())
        };
        return Err(AppError::GitHub { status: code, message: format!("{message} [{path}]") });
    }

    let data = serde_json::from_str::<T>(&text)
        .map_err(|e| AppError::msg(format!("risposta GitHub non interpretabile [{path}]: {e}")))?;
    Ok(Fetched::Fresh { data, etag })
}

pub async fn get_user(http: &reqwest::Client, token: &str) -> AppResult<GhUser> {
    match get::<GhUser>(http, token, "/user", None).await? {
        Fetched::Fresh { data, .. } => Ok(data),
        Fetched::NotModified => Err(AppError::msg("risposta GitHub inattesa (304)")),
    }
}

pub async fn get_pull(
    http: &reqwest::Client,
    token: &str,
    pr: &PrRef,
    etag: Option<&str>,
) -> AppResult<Fetched<GhPull>> {
    let path = format!("/repos/{}/{}/pulls/{}", pr.owner, pr.repo, pr.number);
    get::<GhPull>(http, token, &path, etag).await
}

/// Every label of a repo. GitHub pages at 100; a repo with more than a
/// thousand labels is not a case worth more requests.
pub async fn list_labels(http: &reqwest::Client, token: &str, repo: &RepoRef) -> AppResult<Vec<GhLabel>> {
    let mut out = Vec::new();
    for page in 1..=10 {
        let path = format!("/repos/{}/{}/labels?per_page=100&page={page}", repo.owner, repo.repo);
        let batch = match get::<Vec<GhLabel>>(http, token, &path, None).await? {
            Fetched::Fresh { data, .. } => data,
            Fetched::NotModified => Vec::new(),
        };
        let last = batch.len() < 100;
        out.extend(batch);
        if last {
            break;
        }
    }
    Ok(out)
}

/// The raw `.gitmodules` of the default branch, None if the repo has none.
pub async fn get_gitmodules(http: &reqwest::Client, token: &str, repo: &RepoRef) -> AppResult<Option<String>> {
    let path = format!("/repos/{}/{}/contents/.gitmodules", repo.owner, repo.repo);
    let resp = http
        .get(format!("{BASE}{path}"))
        .bearer_auth(token)
        .header("Accept", "application/vnd.github.raw+json")
        .header("X-GitHub-Api-Version", API_VERSION)
        .send()
        .await?;
    let status = resp.status();
    if status.as_u16() == 404 {
        return Ok(None);
    }
    let text = resp.text().await?;
    if !status.is_success() {
        let message = serde_json::from_str::<ErrorBody>(&text)
            .ok()
            .and_then(|b| b.message)
            .unwrap_or_else(|| status.canonical_reason().unwrap_or("errore").to_string());
        return Err(AppError::GitHub { status: status.as_u16(), message: format!("{message} [{path}]") });
    }
    Ok(Some(text))
}

/// Reopens a closed (not merged) PR. GitHub refuses with 422 when it
/// can't: head branch deleted, or force-pushed since the close.
pub async fn reopen_pull(http: &reqwest::Client, token: &str, pr: &PrRef) -> AppResult<()> {
    let path = format!("/repos/{}/{}/pulls/{}", pr.owner, pr.repo, pr.number);
    let resp = http
        .patch(format!("{BASE}{path}"))
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", API_VERSION)
        .json(&serde_json::json!({ "state": "open" }))
        .send()
        .await?;
    let status = resp.status();
    if status.is_success() {
        return Ok(());
    }
    let text = resp.text().await?;
    let message = serde_json::from_str::<ErrorBody>(&text)
        .ok()
        .and_then(|b| b.message)
        .unwrap_or_else(|| status.canonical_reason().unwrap_or("errore").to_string());
    let hint = match status.as_u16() {
        403 | 404 => " (il token ha il permesso di scrittura sulle pull request?)",
        422 => " (il branch è stato cancellato o riscritto dopo la chiusura?)",
        _ => "",
    };
    Err(AppError::GitHub { status: status.as_u16(), message: format!("{message}{hint} [{path}]") })
}

/// Fetch ignoring any cached ETag: for when the caller needs the content.
pub async fn get_pull_fresh(
    http: &reqwest::Client,
    token: &str,
    pr: &PrRef,
) -> AppResult<(GhPull, Option<String>)> {
    match get_pull(http, token, pr, None).await? {
        Fetched::Fresh { data, etag } => Ok((data, etag)),
        Fetched::NotModified => Err(AppError::msg("risposta GitHub inattesa (304)")),
    }
}
