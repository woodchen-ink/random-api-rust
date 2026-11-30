//! HTTP 处理器; 对外 JSON 一律 camelCase, 外层 `{ code, data, msg }`

pub mod admin_config;
pub mod admin_connections;
pub mod admin_endpoints;
pub mod admin_rules;
pub mod admin_stats;
pub mod auth;
pub mod error;
pub mod public;
pub mod random;
pub mod seo;

use std::sync::Arc;

use rust_web_utils::rrstatic::RRStatic;
use serde::Serialize;

use crate::middleware::rate_limit::RateLimiter;
use crate::model::{BlockedDomainRow, DataSourceRow, EndpointRow};
use crate::pkg::dbtime;
use crate::service::call_stats::Calls;
use crate::service::rules::RuleWithEndpoint;
use crate::service::url_cache::UrlCache;
use crate::service::{Services, connections};

#[derive(Clone)]
pub struct AppState {
    pub services: Arc<Services>,
    pub web: Option<RRStatic>,
    pub limiter: Arc<RateLimiter>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EndpointView {
    pub id: i64,
    pub name: String,
    pub url: String,
    pub description: String,
    pub is_active: bool,
    pub show_on_homepage: bool,
    pub sort_order: i64,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub data_sources: Vec<SourceView>,
    /// 今日 / 累计调用次数 (stats.json)
    pub today_calls: i64,
    pub total_calls: i64,
}

impl EndpointView {
    pub fn new(e: EndpointRow, sources: Vec<SourceView>, calls: Calls) -> Self {
        Self {
            today_calls: calls.today,
            total_calls: calls.total,
            id: e.id,
            name: e.name,
            url: e.url,
            description: e.description.unwrap_or_default(),
            is_active: e.is_active,
            show_on_homepage: e.show_on_homepage,
            sort_order: e.sort_order,
            created_at: dbtime::to_rfc3339(e.created_at.as_deref()),
            updated_at: dbtime::to_rfc3339(e.updated_at.as_deref()),
            data_sources: sources,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceView {
    pub id: i64,
    pub endpoint_id: i64,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    /// 引用对接配置时不含连接字段 (含密钥), 只有数据源自身参数
    pub config: String,
    /// 引用的对接配置; 未引用为 null
    pub connection_id: Option<i64>,
    pub is_active: bool,
    pub last_sync: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    /// 内存中已缓存的 URL 数; 实时类型或尚未拉取时为 null
    pub url_count: Option<usize>,
}

impl SourceView {
    pub fn new(s: DataSourceRow, cache: &UrlCache) -> Self {
        let (config, connection_id) = connections::strip_for_view(s.source_type(), &s.config);
        Self {
            config,
            connection_id,
            url_count: cache.len_of(s.id),
            id: s.id,
            endpoint_id: s.endpoint_id,
            name: s.name,
            kind: s.kind,
            is_active: s.is_active,
            last_sync: dbtime::to_rfc3339(s.last_sync.as_deref()),
            created_at: dbtime::to_rfc3339(s.created_at.as_deref()),
            updated_at: dbtime::to_rfc3339(s.updated_at.as_deref()),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleView {
    pub id: i64,
    pub endpoint_id: Option<i64>,
    /// 绑定端点的名称; 全局规则为 null
    pub endpoint_name: Option<String>,
    pub name: String,
    pub from_url: String,
    pub to_url: String,
    pub is_active: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

impl From<RuleWithEndpoint> for RuleView {
    fn from(r: RuleWithEndpoint) -> Self {
        let rule = r.rule;
        Self {
            id: rule.id,
            endpoint_id: rule.endpoint_id.filter(|id| *id > 0),
            endpoint_name: r.endpoint_name,
            name: rule.name,
            from_url: rule.from_url,
            to_url: rule.to_url,
            is_active: rule.is_active,
            created_at: dbtime::to_rfc3339(rule.created_at.as_deref()),
            updated_at: dbtime::to_rfc3339(rule.updated_at.as_deref()),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockedView {
    pub id: i64,
    pub domain: String,
    pub reason: String,
    pub created_at: Option<String>,
}

impl From<BlockedDomainRow> for BlockedView {
    fn from(b: BlockedDomainRow) -> Self {
        Self {
            id: b.id,
            domain: b.domain,
            reason: b.reason.unwrap_or_default(),
            created_at: dbtime::to_rfc3339(b.created_at.as_deref()),
        }
    }
}
