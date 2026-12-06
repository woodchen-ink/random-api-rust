//! 管理端: 端点与数据源

use axum::extract::{Path, State};
use rust_web_utils::resputil;
use serde::{Deserialize, Serialize};

use super::error::{ApiResult, Json};
use super::{AppState, EndpointView, SourceView};
use crate::pkg::dbtime;
use crate::service::endpoints::{self, EndpointInput, SortItem};
use crate::service::sources::{self, SourceInput};
use crate::service::sync_progress::SyncProgress;

pub async fn list(State(app): State<AppState>) -> ApiResult<Vec<EndpointView>> {
    let s = &app.services;
    let rows = endpoints::list(s).await?;
    Ok(resputil::ok(
        rows.into_iter()
            .map(|r| {
                let sources = r
                    .sources
                    .into_iter()
                    .map(|src| SourceView::new(src, &s.cache))
                    .collect();
                {
                    let calls = s.call_stats.get(&r.endpoint.url);
                    EndpointView::new(r.endpoint, sources, calls)
                }
            })
            .collect(),
    ))
}

pub async fn create(
    State(app): State<AppState>,
    Json(input): Json<EndpointInput>,
) -> ApiResult<EndpointView> {
    let e = endpoints::create(&app.services, input).await?;
    Ok(resputil::ok(EndpointView::new(
        e,
        Vec::new(),
        Default::default(),
    )))
}

pub async fn update(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<EndpointInput>,
) -> ApiResult<EndpointView> {
    let s = &app.services;
    let e = endpoints::update(s, id, input).await?;
    let sources = sources::list_for_endpoint(s, id)
        .await?
        .into_iter()
        .map(|src| SourceView::new(src, &s.cache))
        .collect();
    Ok(resputil::ok({
        let calls = s.call_stats.get(&e.url);
        EndpointView::new(e, sources, calls)
    }))
}

pub async fn delete(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<serde_json::Value> {
    endpoints::delete(&app.services, id).await?;
    Ok(resputil::ok(serde_json::json!({})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReorderInput {
    items: Vec<SortItem>,
}

pub async fn reorder(
    State(app): State<AppState>,
    Json(input): Json<ReorderInput>,
) -> ApiResult<serde_json::Value> {
    endpoints::reorder(&app.services, &input.items).await?;
    Ok(resputil::ok(serde_json::json!({})))
}

pub async fn list_sources(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Vec<SourceView>> {
    let s = &app.services;
    let rows = sources::list_for_endpoint(s, id).await?;
    Ok(resputil::ok(
        rows.into_iter()
            .map(|r| SourceView::new(r, &s.cache))
            .collect(),
    ))
}

pub async fn create_source(
    State(app): State<AppState>,
    Path(endpoint_id): Path<i64>,
    Json(input): Json<SourceInput>,
) -> ApiResult<SourceView> {
    let s = &app.services;
    let row = sources::create(s, endpoint_id, input).await?;
    Ok(resputil::ok(SourceView::new(row, &s.cache)))
}

pub async fn update_source(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<SourceInput>,
) -> ApiResult<SourceView> {
    let s = &app.services;
    let row = sources::update(s, id, input).await?;
    Ok(resputil::ok(SourceView::new(row, &s.cache)))
}

pub async fn delete_source(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<serde_json::Value> {
    sources::delete(&app.services, id).await?;
    Ok(resputil::ok(serde_json::json!({})))
}

pub async fn sync_source(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<SourceView> {
    let s = &app.services;
    let row = sources::sync(s, id).await?;
    Ok(resputil::ok(SourceView::new(row, &s.cache)))
}

/// 数据源最近一次拉取的进度; `running` 为 false 时 `urlCount` / `error` 二选一给出结果
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncProgressView {
    source_id: i64,
    running: bool,
    started_at: String,
    finished_at: Option<String>,
    /// 兰空当前相册与序号 (从 1 开始); S3 单目录 / 手动为空
    group: String,
    group_index: usize,
    group_count: usize,
    /// 当前分组已完成页数与总页数; 总页数未知 (S3) 为 0
    page: u32,
    page_count: u32,
    collected: usize,
    retry_at: Option<String>,
    url_count: Option<usize>,
    error: String,
}

impl From<SyncProgress> for SyncProgressView {
    fn from(p: SyncProgress) -> Self {
        Self {
            source_id: p.source_id,
            running: p.running,
            started_at: dbtime::rfc3339(&p.started_at),
            finished_at: p.finished_at.as_ref().map(dbtime::rfc3339),
            group: p.group,
            group_index: p.group_index,
            group_count: p.group_count,
            page: p.page,
            page_count: p.page_count,
            collected: p.collected,
            retry_at: p.retry_at.as_ref().map(dbtime::rfc3339),
            url_count: p.url_count,
            error: p.error,
        }
    }
}

/// 各列表型数据源最近一次拉取的进度, 前端轮询
pub async fn sync_progress(State(app): State<AppState>) -> ApiResult<Vec<SyncProgressView>> {
    Ok(resputil::ok(
        app.services
            .cache
            .progress()
            .into_iter()
            .map(SyncProgressView::from)
            .collect(),
    ))
}
