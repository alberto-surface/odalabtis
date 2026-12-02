use crate::error::{AppError, AppResult};
use serde::de::DeserializeOwned;
use serde::Deserialize;

const BASE: &str = "https://app.asana.com/api/1.0";
/// Asana answers 429 with a Retry-After; a handful of retries covers a
/// burst without turning a genuine outage into a long hang.
const MAX_RETRIES: usize = 3;

#[derive(Deserialize)]
struct Envelope<T> {
    data: T,
    #[serde(default)]
    next_page: Option<NextPage>,
}

#[derive(Deserialize)]
struct NextPage {
    #[serde(default)]
    offset: Option<String>,
}

#[derive(Deserialize)]
struct ErrorEnvelope {
    #[serde(default)]
    errors: Vec<ErrorDetail>,
}

#[derive(Deserialize)]
struct ErrorDetail {
    #[serde(default)]
    message: Option<String>,
}

pub type Params<'a> = &'a [(&'a str, String)];

#[derive(Clone, Copy)]
enum Method {
    Get,
    Post,
    Put,
}

async fn request<T: DeserializeOwned>(
    http: &reqwest::Client,
    pat: &str,
    method: Method,
    path: &str,
    params: &[(&str, String)],
    body: Option<&serde_json::Value>,
) -> AppResult<Envelope<T>> {
    let url = format!("{BASE}{path}");

    for attempt in 0..=MAX_RETRIES {
        let mut req = match method {
            Method::Get => http.get(&url),
            Method::Post => http.post(&url),
            Method::Put => http.put(&url),
        }
        .bearer_auth(pat)
        .header("Accept", "application/json");
        if !params.is_empty() {
            req = req.query(params);
        }
        if let Some(b) = body {
            // Every Asana write is wrapped in a `data` envelope.
            req = req.json(&serde_json::json!({ "data": b }));
        }

        let response = req.send().await?;
        let status = response.status();

        if status.as_u16() == 429 && attempt < MAX_RETRIES {
            let wait = response
                .headers()
                .get("Retry-After")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(5);
            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
            continue;
        }

        let text = response.text().await?;

        if !status.is_success() {
            let message = serde_json::from_str::<ErrorEnvelope>(&text)
                .ok()
                .and_then(|e| e.errors.into_iter().next())
                .and_then(|e| e.message)
                .unwrap_or_else(|| status.canonical_reason().unwrap_or("errore").to_string());
            return Err(AppError::Asana {
                status: status.as_u16(),
                message: format!("{message} [{path}]"),
            });
        }

        return serde_json::from_str::<Envelope<T>>(&text).map_err(|e| {
            AppError::msg(format!("risposta Asana non interpretabile [{path}]: {e}"))
        });
    }

    Err(AppError::msg("Asana continua a rispondere 429"))
}

/// Does the task exist? Ok(false) only when Asana itself says it doesn't:
/// a 404 carrying Asana's JSON error body. A 404 from anything in between
/// (proxy, captive portal, an error page) has no such body and is an
/// error, never a "deleted"; so are network failures.
pub async fn task_exists(http: &reqwest::Client, pat: &str, gid: &str) -> AppResult<bool> {
    let path = format!("/tasks/{gid}");
    let resp = http
        .get(format!("{BASE}{path}"))
        .bearer_auth(pat)
        .header("Accept", "application/json")
        .query(&[("opt_fields", "gid")])
        .send()
        .await?;
    let status = resp.status();
    if status.is_success() {
        return Ok(true);
    }
    let text = resp.text().await?;
    let from_asana = serde_json::from_str::<ErrorEnvelope>(&text)
        .map(|e| !e.errors.is_empty())
        .unwrap_or(false);
    if status.as_u16() == 404 && from_asana {
        return Ok(false);
    }
    Err(AppError::Asana {
        status: status.as_u16(),
        message: format!("verifica del task non conclusiva [{path}]"),
    })
}

pub async fn get<T: DeserializeOwned>(
    http: &reqwest::Client,
    pat: &str,
    path: &str,
    params: Params<'_>,
) -> AppResult<T> {
    Ok(request::<T>(http, pat, Method::Get, path, params, None).await?.data)
}

/// Writes answer with the resource (or `{}`); callers here only care that
/// it succeeded.
pub async fn post(http: &reqwest::Client, pat: &str, path: &str, body: serde_json::Value) -> AppResult<()> {
    request::<serde_json::Value>(http, pat, Method::Post, path, &[], Some(&body)).await?;
    Ok(())
}

pub async fn put(http: &reqwest::Client, pat: &str, path: &str, body: serde_json::Value) -> AppResult<()> {
    request::<serde_json::Value>(http, pat, Method::Put, path, &[], Some(&body)).await?;
    Ok(())
}

/// Walks `next_page.offset` to the end.
pub async fn get_all<T: DeserializeOwned>(
    http: &reqwest::Client,
    pat: &str,
    path: &str,
    params: Params<'_>,
) -> AppResult<Vec<T>> {
    let mut out: Vec<T> = Vec::new();
    let mut offset: Option<String> = None;

    loop {
        let mut page: Vec<(&str, String)> = params.to_vec();
        page.push(("limit", "100".to_string()));
        if let Some(ref o) = offset {
            page.push(("offset", o.clone()));
        }

        let env = request::<Vec<T>>(http, pat, Method::Get, path, &page, None).await?;
        out.extend(env.data);

        match env.next_page.and_then(|p| p.offset) {
            Some(next) => offset = Some(next),
            None => break,
        }
    }

    Ok(out)
}
