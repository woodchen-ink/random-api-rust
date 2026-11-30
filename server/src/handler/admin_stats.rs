//! 管理端: 来源域名统计与黑名单

use axum::extract::{Query, State};
use rust_web_utils::resputil;
use serde::{Deserialize, Serialize};

use super::error::{ApiResult, Json};
use super::{AppState, BlockedView};
use crate::service::domain_stats::{DailyPoint, DomainCount, PathCount, Range, Summary};
use crate::service::error::ServiceError;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DomainStatsView {
    summary: Summary,
    top_24_hours: Vec<DomainCount>,
    top_7_days: Vec<DomainCount>,
    top_30_days: Vec<DomainCount>,
    top_total: Vec<DomainCount>,
}

/// GET /api/admin/domain-stats — 四个时间范围的 Top 30 与全量合计
pub async fn overview(State(app): State<AppState>) -> ApiResult<DomainStatsView> {
    let d = &app.services.domain_stats;
    Ok(resputil::ok(DomainStatsView {
        summary: d.summary().await?,
        top_24_hours: d.top_domains(Range::Day).await?,
        top_7_days: d.top_domains(Range::Week).await?,
        top_30_days: d.top_domains(Range::Month).await?,
        top_total: d.top_domains(Range::Total).await?,
    }))
}

#[derive(Deserialize)]
pub struct PathsQuery {
    domain: String,
    #[serde(default)]
    range: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathsView {
    domain: String,
    range: &'static str,
    paths: Vec<PathCount>,
}

/// GET /api/admin/domain-stats/paths?domain=&range=24h|7d|30d|total
pub async fn paths(
    State(app): State<AppState>,
    Query(q): Query<PathsQuery>,
) -> ApiResult<PathsView> {
    let domain = q.domain.trim().to_ascii_lowercase();
    if domain.is_empty() {
        return Err(ServiceError::Invalid("domain is required").into());
    }
    let range = if q.range.is_empty() {
        Range::Day
    } else {
        Range::parse(&q.range).ok_or(ServiceError::Invalid("invalid range"))?
    };
    let paths = app
        .services
        .domain_stats
        .domain_paths(&domain, range)
        .await?;
    Ok(resputil::ok(PathsView {
        domain,
        range: range.as_str(),
        paths,
    }))
}

#[derive(Deserialize)]
pub struct TrendQuery {
    days: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrendView {
    days: i64,
    series: Vec<DailyPoint>,
}

/// GET /api/admin/domain-stats/trend?days=N (默认 30, 最多 90)
pub async fn trend(
    State(app): State<AppState>,
    Query(q): Query<TrendQuery>,
) -> ApiResult<TrendView> {
    let days = q.days.unwrap_or(30).clamp(1, 90);
    let series = app.services.domain_stats.daily_series(days).await?;
    Ok(resputil::ok(TrendView { days, series }))
}

#[derive(Deserialize)]
pub struct BlockInput {
    domain: String,
    blocked: bool,
    #[serde(default)]
    reason: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockView {
    domain: String,
    blocked: bool,
}

/// PUT /api/admin/domain-stats/block
pub async fn set_block(
    State(app): State<AppState>,
    Json(input): Json<BlockInput>,
) -> ApiResult<BlockView> {
    let domain = app
        .services
        .domain_stats
        .set_blocked(&input.domain, input.blocked, &input.reason)
        .await?;
    Ok(resputil::ok(BlockView {
        domain,
        blocked: input.blocked,
    }))
}

/// GET /api/admin/blocked-domains
pub async fn blocked(State(app): State<AppState>) -> ApiResult<Vec<BlockedView>> {
    let rows = app.services.domain_stats.list_blocked().await?;
    Ok(resputil::ok(
        rows.into_iter().map(BlockedView::from).collect(),
    ))
}
