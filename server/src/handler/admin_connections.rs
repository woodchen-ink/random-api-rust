//! 管理端: 对接配置 (兰空 / S3 连接信息); 密钥不回显, 只给末 4 位提示

use axum::extract::{Path, State};
use rust_web_utils::resputil;
use serde::Serialize;

use super::AppState;
use super::error::{ApiResult, Json};
use crate::pkg::dbtime;
use crate::service::browse::{self, BrowseInput, BrowseItem};
use crate::service::connections::{
    self, ConnectionConfig, ConnectionInput, ConnectionWithUsage, ImportResult,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionView {
    id: i64,
    name: String,
    kind: String,
    /// 密钥字段 (apiToken / secretAccessKey) 恒为空串, 编辑时留空即沿用原值
    config: ConnectionConfig,
    /// 密钥末 4 位, 如 `••••a1b2`; 未设置为 null
    secret_hint: Option<String>,
    /// 引用它的数据源数; 大于 0 时不能删除
    used_by: i64,
    updated_at: Option<String>,
}

impl From<ConnectionWithUsage> for ConnectionView {
    fn from(c: ConnectionWithUsage) -> Self {
        let mut config = c.row.parsed();
        let kind = c.row.source_type();
        let secret = kind
            .map(|k| config.secret(k).to_owned())
            .unwrap_or_default();
        let secret_hint = (!secret.is_empty()).then(|| {
            let tail: String = secret
                .chars()
                .rev()
                .take(4)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            format!("••••{tail}")
        });
        config.api_token.clear();
        config.secret_access_key.clear();
        Self {
            id: c.row.id,
            name: c.row.name,
            kind: c.row.kind,
            config,
            secret_hint,
            used_by: c.used_by,
            updated_at: dbtime::to_rfc3339(c.row.updated_at.as_deref()),
        }
    }
}

pub async fn list(State(app): State<AppState>) -> ApiResult<Vec<ConnectionView>> {
    let rows = connections::list(&app.services).await?;
    Ok(resputil::ok(
        rows.into_iter().map(ConnectionView::from).collect(),
    ))
}

pub async fn create(
    State(app): State<AppState>,
    Json(input): Json<ConnectionInput>,
) -> ApiResult<ConnectionView> {
    Ok(resputil::ok(
        connections::create(&app.services, input).await?.into(),
    ))
}

pub async fn update(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<ConnectionInput>,
) -> ApiResult<ConnectionView> {
    Ok(resputil::ok(
        connections::update(&app.services, id, input).await?.into(),
    ))
}

pub async fn delete(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<serde_json::Value> {
    connections::delete(&app.services, id).await?;
    Ok(resputil::ok(serde_json::json!({})))
}

pub async fn import(State(app): State<AppState>) -> ApiResult<ImportResult> {
    Ok(resputil::ok(
        connections::import_from_sources(&app.services).await?,
    ))
}

/// 列出兰空相册 / S3 目录, 供数据源表单勾选
pub async fn browse(
    State(app): State<AppState>,
    Json(input): Json<BrowseInput>,
) -> ApiResult<Vec<BrowseItem>> {
    Ok(resputil::ok(browse::browse(&app.services, input).await?))
}
