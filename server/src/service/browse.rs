//! 数据源表单的候选项浏览: 兰空列出相册, S3 按层级列出目录, 供后台勾选而不必手填。
//!
//! 连接信息取自对接配置 (`connectionId`) 或表单里手动填写的连接字段。

use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::Services;
use super::connections::{self, ConnectionConfig};
use super::error::{ServiceError, ServiceResult};
use super::fetch::s3;
use crate::model::{S3Config, SourceType};

const TIMEOUT: Duration = Duration::from_secs(20);
/// 兰空相册 / S3 目录最多翻的页数, 防止异常上游无限翻页
const MAX_PAGES: u32 = 50;
const DEFAULT_LANKONG_API: &str = "https://img.czl.net/api/v1/images";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowseInput {
    pub kind: String,
    /// 非空时忽略 `config`
    #[serde(default)]
    pub connection_id: Option<i64>,
    #[serde(default)]
    pub config: ConnectionConfig,
    /// S3 当前所在目录, 空为存储桶根
    #[serde(default)]
    pub prefix: String,
}

/// 一个候选项: 兰空相册 (id 为相册 ID) 或 S3 目录 (id 为完整路径, 不带首尾斜杠)
#[derive(Debug, Serialize, PartialEq)]
pub struct BrowseItem {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<i64>,
}

pub async fn browse(s: &Services, input: BrowseInput) -> ServiceResult<Vec<BrowseItem>> {
    let kind = connections::parse_kind(&input.kind)?;
    let cfg = match input.connection_id {
        Some(id) => {
            let conn = connections::get(s, id).await?;
            if conn.source_type() != Some(kind) {
                return Err(ServiceError::Invalid(
                    "connection kind does not match data source type",
                ));
            }
            conn.parsed()
        }
        None => input.config.trimmed(),
    };
    connections::validate(kind, &cfg)?;
    match kind {
        SourceType::Lankong => lankong_albums(&s.http, &cfg).await,
        _ => s3_folders(&s.http, &cfg, &input.prefix).await,
    }
}

/// 由图片接口地址推出相册接口地址 (`…/api/v1/images` → `…/api/v1/albums`)
fn lankong_albums_url(base: &str) -> String {
    let base = if base.trim().is_empty() {
        DEFAULT_LANKONG_API
    } else {
        base.trim()
    };
    let base = base.trim_end_matches('/');
    let parent = match base.rfind('/') {
        Some(i) if i > "https://".len() => &base[..i],
        _ => base,
    };
    format!("{parent}/albums")
}

#[derive(Deserialize)]
struct AlbumsResp {
    #[serde(default)]
    status: bool,
    #[serde(default)]
    message: String,
    #[serde(default)]
    data: AlbumsPage,
}

#[derive(Deserialize, Default)]
struct AlbumsPage {
    #[serde(default)]
    last_page: u32,
    #[serde(default)]
    data: Vec<Album>,
}

#[derive(Deserialize)]
struct Album {
    id: serde_json::Value,
    #[serde(default)]
    name: String,
    #[serde(default)]
    image_num: Option<i64>,
}

async fn lankong_albums(
    http: &reqwest::Client,
    cfg: &ConnectionConfig,
) -> ServiceResult<Vec<BrowseItem>> {
    let url = lankong_albums_url(&cfg.base_url);
    let upstream = |e: String| ServiceError::Upstream(format!("lankong albums: {e}"));
    let mut items = Vec::new();
    for page in 1..=MAX_PAGES {
        let resp = http
            .get(&url)
            .query(&[("page", page)])
            .bearer_auth(&cfg.api_token)
            .header(reqwest::header::ACCEPT, "application/json")
            .timeout(TIMEOUT)
            .send()
            .await
            .map_err(|e| upstream(e.to_string()))?;
        if resp.status() != reqwest::StatusCode::OK {
            return Err(upstream(format!("status {}", resp.status())));
        }
        let body: AlbumsResp = resp.json().await.map_err(|e| upstream(e.to_string()))?;
        if !body.status {
            return Err(upstream(body.message));
        }
        items.extend(body.data.data.into_iter().map(|a| BrowseItem {
            id: match a.id {
                serde_json::Value::String(s) => s,
                v => v.to_string(),
            },
            name: a.name,
            count: a.image_num,
        }));
        if page >= body.data.last_page {
            break;
        }
    }
    Ok(items)
}

async fn s3_folders(
    http: &reqwest::Client,
    cfg: &ConnectionConfig,
    prefix: &str,
) -> ServiceResult<Vec<BrowseItem>> {
    let sc = S3Config {
        endpoint: cfg.endpoint.clone(),
        bucket_name: cfg.bucket_name.clone(),
        region: cfg.region.clone(),
        access_key_id: cfg.access_key_id.clone(),
        secret_access_key: cfg.secret_access_key.clone(),
        list_objects_version: cfg.list_objects_version.clone(),
        use_path_style: cfg.use_path_style,
        ..S3Config::default()
    };
    let folders = tokio::time::timeout(
        TIMEOUT,
        s3::list_folders(http, &sc, prefix, MAX_PAGES as usize),
    )
    .await
    .map_err(|_| ServiceError::Upstream("s3 list: timeout".into()))?
    .map_err(|e| ServiceError::Upstream(format!("s3 list: {e}")))?;
    Ok(folders
        .into_iter()
        .map(|id| BrowseItem {
            name: id.rsplit('/').next().unwrap_or(&id).to_owned(),
            id,
            count: None,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn albums_url() {
        assert_eq!(lankong_albums_url(""), "https://img.czl.net/api/v1/albums");
        assert_eq!(
            lankong_albums_url("https://img.example.com/api/v1/images"),
            "https://img.example.com/api/v1/albums"
        );
        assert_eq!(
            lankong_albums_url("https://img.example.com/api/v1/images/"),
            "https://img.example.com/api/v1/albums"
        );
    }

    #[test]
    fn decode_albums() {
        let body = r#"{"status":true,"data":{"last_page":2,"data":[{"id":12,"name":"猫","image_num":3},{"id":"18","name":"狗"}]}}"#;
        let r: AlbumsResp = serde_json::from_str(body).unwrap();
        assert_eq!(r.data.last_page, 2);
        assert_eq!(r.data.data[0].image_num, Some(3));
        assert!(r.data.data[1].image_num.is_none());
    }
}
