//! 管理端: URL 替换规则

use axum::extract::{Path, State};
use rust_web_utils::resputil;

use super::error::{ApiResult, Json};
use super::{AppState, RuleView};
use crate::service::rules::{self, RuleInput};

pub async fn list(State(app): State<AppState>) -> ApiResult<Vec<RuleView>> {
    let rows = rules::list(&app.services).await?;
    Ok(resputil::ok(rows.into_iter().map(RuleView::from).collect()))
}

pub async fn create(
    State(app): State<AppState>,
    Json(input): Json<RuleInput>,
) -> ApiResult<RuleView> {
    Ok(resputil::ok(
        rules::create(&app.services, input).await?.into(),
    ))
}

pub async fn update(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<RuleInput>,
) -> ApiResult<RuleView> {
    Ok(resputil::ok(
        rules::update(&app.services, id, input).await?.into(),
    ))
}

pub async fn delete(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<serde_json::Value> {
    rules::delete(&app.services, id).await?;
    Ok(resputil::ok(serde_json::json!({})))
}
