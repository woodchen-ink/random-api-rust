//! 兰空图床: 按相册逐页拉取全部图片地址, 429 按固定退避序列重试

use std::time::Duration;

use serde::Deserialize;

use super::FetchResult;
use crate::model::LankongConfig;
use crate::service::sync_progress::Reporter;

const DEFAULT_BASE_URL: &str = "https://img.czl.net/api/v1/images";
const PAGE_TIMEOUT: Duration = Duration::from_secs(60);
/// 429 退避序列 (秒), 超出取最后一个
const RATE_LIMIT_DELAYS: [u64; 8] = [0, 15, 15, 30, 30, 60, 60, 180];

#[derive(Deserialize)]
struct PageResp {
    #[serde(default)]
    status: bool,
    #[serde(default)]
    message: String,
    #[serde(default)]
    data: PageData,
}

#[derive(Deserialize, Default)]
struct PageData {
    #[serde(default)]
    last_page: u32,
    #[serde(default)]
    data: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    links: Links,
}

#[derive(Deserialize)]
struct Links {
    #[serde(default)]
    url: String,
}

enum PageError {
    RateLimited,
    Other(String),
}

pub async fn fetch(
    http: &reqwest::Client,
    raw_config: &str,
    max_retries: u32,
    rep: &Reporter,
) -> FetchResult<Vec<String>> {
    let cfg: LankongConfig =
        serde_json::from_str(raw_config).map_err(|e| format!("invalid lankong config: {e}"))?;
    let base = if cfg.base_url.trim().is_empty() {
        DEFAULT_BASE_URL
    } else {
        cfg.base_url.trim()
    };

    let mut all = Vec::new();
    let mut failed_albums = 0usize;
    for (i, album) in cfg.album_ids.iter().enumerate() {
        rep.group(album, i + 1, cfg.album_ids.len());
        match fetch_album(http, base, album, &cfg.api_token, max_retries, rep).await {
            Ok(urls) => {
                tracing::info!(album = %album, count = urls.len(), "lankong album fetched");
                all.extend(urls);
            }
            Err(e) => {
                failed_albums += 1;
                tracing::warn!(album = %album, error = %e, "lankong album failed");
            }
        }
    }
    if all.is_empty() && failed_albums > 0 {
        return Err(format!("all {failed_albums} albums failed"));
    }
    Ok(all)
}

async fn fetch_album(
    http: &reqwest::Client,
    base: &str,
    album: &str,
    token: &str,
    max_retries: u32,
    rep: &Reporter,
) -> FetchResult<Vec<String>> {
    let first = fetch_page_with_retry(http, base, album, 1, token, max_retries, rep).await?;
    let last_page = first.last_page.max(1);
    let mut urls: Vec<String> = collect(first);
    rep.page(1, last_page, urls.len());
    for page in 2..=last_page {
        match fetch_page_with_retry(http, base, album, page, token, max_retries, rep).await {
            Ok(data) => {
                let got = collect(data);
                rep.page(page, last_page, got.len());
                urls.extend(got);
            }
            // 单页失败不放弃整个相册, 与 Go 版一致
            Err(e) => {
                rep.page(page, last_page, 0);
                tracing::warn!(album, page, error = %e, "lankong page failed");
            }
        }
    }
    Ok(urls)
}

fn collect(data: PageData) -> Vec<String> {
    data.data
        .into_iter()
        .map(|i| i.links.url)
        .filter(|u| !u.is_empty())
        .collect()
}

async fn fetch_page_with_retry(
    http: &reqwest::Client,
    base: &str,
    album: &str,
    page: u32,
    token: &str,
    max_retries: u32,
    rep: &Reporter,
) -> FetchResult<PageData> {
    let mut attempt: u32 = 0;
    loop {
        let err = match fetch_page(http, base, album, page, token).await {
            Ok(data) => return Ok(data),
            Err(e) => e,
        };
        if attempt >= max_retries {
            return Err(match err {
                PageError::RateLimited => "rate limited (429)".into(),
                PageError::Other(e) => e,
            });
        }
        let delay = match &err {
            PageError::RateLimited => {
                let idx = (attempt as usize).min(RATE_LIMIT_DELAYS.len() - 1);
                Duration::from_secs(RATE_LIMIT_DELAYS[idx])
            }
            PageError::Other(_) => Duration::from_secs(u64::from(attempt) + 1),
        };
        tracing::debug!(album, page, attempt, ?delay, "lankong retry");
        rep.retry(chrono::Utc::now() + delay);
        tokio::time::sleep(delay).await;
        attempt += 1;
    }
}

async fn fetch_page(
    http: &reqwest::Client,
    base: &str,
    album: &str,
    page: u32,
    token: &str,
) -> Result<PageData, PageError> {
    let resp = http
        .get(base)
        .query(&[("album_id", album), ("page", &page.to_string())])
        .bearer_auth(token)
        .header(reqwest::header::ACCEPT, "application/json")
        .timeout(PAGE_TIMEOUT)
        .send()
        .await
        .map_err(|e| PageError::Other(format!("request: {e}")))?;
    if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(PageError::RateLimited);
    }
    if resp.status() != reqwest::StatusCode::OK {
        return Err(PageError::Other(format!("status {}", resp.status())));
    }
    let body: PageResp = resp
        .json()
        .await
        .map_err(|e| PageError::Other(format!("decode: {e}")))?;
    if !body.status {
        return Err(PageError::Other(format!("api error: {}", body.message)));
    }
    Ok(body.data)
}
