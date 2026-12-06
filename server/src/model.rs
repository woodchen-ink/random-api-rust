//! 数据库行结构与数据源配置结构。
//!
//! 行结构只在服务内部使用; 对外 JSON 结构定义在 `handler` 各模块, 字段统一 camelCase。
//! 数据源的 `config` 列是 Go 版写入的 JSON 字符串 (snake_case 键), 这里原样解析以兼容已有数据。

use serde::{Deserialize, Serialize};

/// 数据源类型; 序列化值即数据库 `type` 列的取值
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SourceType {
    #[serde(rename = "lankong")]
    Lankong,
    #[serde(rename = "manual")]
    Manual,
    #[serde(rename = "api_get")]
    ApiGet,
    #[serde(rename = "api_post")]
    ApiPost,
    #[serde(rename = "endpoint")]
    Endpoint,
    #[serde(rename = "s3")]
    S3,
}

impl SourceType {
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw {
            "lankong" => Self::Lankong,
            "manual" => Self::Manual,
            "api_get" => Self::ApiGet,
            "api_post" => Self::ApiPost,
            "endpoint" => Self::Endpoint,
            "s3" => Self::S3,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lankong => "lankong",
            Self::Manual => "manual",
            Self::ApiGet => "api_get",
            Self::ApiPost => "api_post",
            Self::Endpoint => "endpoint",
            Self::S3 => "s3",
        }
    }

    /// 每次请求都实时获取, 不进 URL 缓存
    pub fn is_realtime(self) -> bool {
        matches!(self, Self::ApiGet | Self::ApiPost | Self::Endpoint)
    }

    /// 需要每 24 小时定期重新拉取的远程列表型数据源
    pub fn needs_periodic_refresh(self) -> bool {
        matches!(self, Self::Lankong | Self::S3)
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct EndpointRow {
    pub id: i64,
    pub name: String,
    pub url: String,
    pub description: Option<String>,
    pub is_active: bool,
    pub show_on_homepage: bool,
    pub sort_order: i64,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct DataSourceRow {
    pub id: i64,
    pub endpoint_id: i64,
    pub name: String,
    #[sqlx(rename = "type")]
    pub kind: String,
    pub config: String,
    pub is_active: bool,
    pub last_sync: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

impl DataSourceRow {
    pub fn source_type(&self) -> Option<SourceType> {
        SourceType::parse(&self.kind)
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct UrlRuleRow {
    pub id: i64,
    pub endpoint_id: Option<i64>,
    pub name: String,
    pub from_url: String,
    pub to_url: String,
    pub is_active: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct BlockedDomainRow {
    pub id: i64,
    pub domain: String,
    pub reason: Option<String>,
    pub created_at: Option<String>,
}

// ---- 数据源 config 列的 JSON 结构 (键名沿用 Go 版) ----

#[derive(Debug, Clone, Default, Deserialize)]
pub struct LankongConfig {
    #[serde(default)]
    pub api_token: String,
    #[serde(default)]
    pub album_ids: Vec<String>,
    #[serde(default)]
    pub base_url: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ManualConfig {
    #[serde(default)]
    pub urls: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ApiConfig {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub headers: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub url_field: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct EndpointRefConfig {
    #[serde(default)]
    pub endpoint_ids: Vec<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct S3Config {
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub bucket_name: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub access_key_id: String,
    #[serde(default)]
    pub secret_access_key: String,
    #[serde(default)]
    pub list_objects_version: String,
    #[serde(default)]
    pub use_path_style: bool,
    #[serde(default)]
    pub remove_bucket: bool,
    #[serde(default)]
    pub custom_domain: String,
    /// 要提取的目录 (可多个), 如 `img/cat`; 为空时看旧版 `folder_path`
    #[serde(default)]
    pub folder_paths: Vec<String>,
    /// 旧版单个目录, 仅读取兼容
    #[serde(default)]
    pub folder_path: String,
    #[serde(default)]
    pub include_subfolders: bool,
    #[serde(default)]
    pub file_extensions: Vec<String>,
}

impl S3Config {
    /// 实际要拉取的目录 (去掉首尾斜杠); 空串表示整个存储桶
    pub fn folders(&self) -> Vec<String> {
        let out: Vec<String> = self
            .folder_paths
            .iter()
            .map(|p| p.trim().trim_matches('/').to_owned())
            .filter(|p| !p.is_empty())
            .collect();
        if out.is_empty() {
            vec![self.folder_path.trim().trim_matches('/').to_owned()]
        } else {
            out
        }
    }
}
