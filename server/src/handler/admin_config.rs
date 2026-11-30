//! 管理端: 首页内容与通用键值配置

use axum::extract::{Path, State};
use rust_web_utils::resputil;
use serde::{Deserialize, Serialize};

use super::AppState;
use super::error::{ApiResult, Json};
use crate::pkg::dbtime;
use crate::service::error::ServiceError;
use crate::service::settings::{HOMEPAGE_CONTENT, PROTECTED_KEYS};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeContent {
    content: String,
}

pub async fn get_home(State(app): State<AppState>) -> ApiResult<HomeContent> {
    let content = app
        .services
        .settings
        .get(HOMEPAGE_CONTENT)
        .await?
        .unwrap_or_default();
    Ok(resputil::ok(HomeContent { content }))
}

pub async fn put_home(
    State(app): State<AppState>,
    Json(input): Json<HomeContent>,
) -> ApiResult<HomeContent> {
    app.services
        .settings
        .set(HOMEPAGE_CONTENT, &input.content, "string")
        .await?;
    Ok(resputil::ok(input))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigView {
    key: String,
    value: String,
    #[serde(rename = "type")]
    kind: String,
    updated_at: Option<String>,
    /// 受保护的键 (如首页内容) 不能在通用配置里删除
    deletable: bool,
}

pub async fn list(State(app): State<AppState>) -> ApiResult<Vec<ConfigView>> {
    let rows = app.services.settings.list().await?;
    Ok(resputil::ok(
        rows.into_iter()
            .map(|r| ConfigView {
                deletable: !PROTECTED_KEYS.contains(&r.key.as_str()),
                key: r.key,
                value: r.value.unwrap_or_default(),
                kind: r.kind.unwrap_or_else(|| "string".into()),
                updated_at: dbtime::to_rfc3339(r.updated_at.as_deref()),
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigInput {
    value: String,
    #[serde(default, rename = "type")]
    kind: String,
}

pub async fn put(
    State(app): State<AppState>,
    Path(key): Path<String>,
    Json(input): Json<ConfigInput>,
) -> ApiResult<serde_json::Value> {
    let key = key.trim();
    if key.is_empty() || key.len() > 100 {
        return Err(ServiceError::Invalid("invalid config key").into());
    }
    let kind = match input.kind.as_str() {
        "" => "string",
        k @ ("string" | "number" | "boolean" | "json") => k,
        _ => return Err(ServiceError::Invalid("invalid config type").into()),
    };
    app.services.settings.set(key, &input.value, kind).await?;
    Ok(resputil::ok(serde_json::json!({})))
}

pub async fn delete(
    State(app): State<AppState>,
    Path(key): Path<String>,
) -> ApiResult<serde_json::Value> {
    if PROTECTED_KEYS.contains(&key.as_str()) {
        return Err(ServiceError::Invalid("config key is protected").into());
    }
    if !app.services.settings.delete(&key).await? {
        return Err(ServiceError::NotFound("config not found").into());
    }
    Ok(resputil::ok(serde_json::json!({})))
}
