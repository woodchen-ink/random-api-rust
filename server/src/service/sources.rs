//! 数据源管理 (后台 CRUD 与手动同步)

use serde::Deserialize;

use super::error::{ServiceError, ServiceResult};
use super::preloader;
use super::{Services, connections};
use crate::model::{
    ApiConfig, DataSourceRow, EndpointRefConfig, LankongConfig, S3Config, SourceType,
};
use crate::pkg::dbtime;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceInput {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    /// 数据源配置 JSON 字符串 (manual 也可以是逐行文本), 原样入库
    pub config: String,
    #[serde(default = "default_true")]
    pub is_active: bool,
}

fn default_true() -> bool {
    true
}

const SELECT: &str = "SELECT id, endpoint_id, name, type, config, is_active, last_sync, created_at, updated_at FROM data_sources";

/// 校验输入并解析出最终入库的 config (引用对接配置时已合并连接字段)
async fn prepare(s: &Services, input: &SourceInput) -> ServiceResult<(String, SourceType, String)> {
    let name = input.name.trim().to_owned();
    if name.is_empty() {
        return Err(ServiceError::Invalid("name is required"));
    }
    let kind = SourceType::parse(&input.kind)
        .ok_or(ServiceError::Invalid("unsupported data source type"))?;
    if input.config.trim().is_empty() {
        return Err(ServiceError::Invalid("config is required"));
    }
    let config = connections::resolve_source_config(s, kind, &input.config).await?;
    validate_config(kind, &config)?;
    Ok((name, kind, config))
}

fn validate_config(kind: SourceType, config: &str) -> ServiceResult<()> {
    let bad = |_| ServiceError::Invalid("config does not match data source type");
    match kind {
        SourceType::Manual => {}
        SourceType::Lankong => {
            let c: LankongConfig = serde_json::from_str(config).map_err(bad)?;
            if c.api_token.trim().is_empty() || c.album_ids.is_empty() {
                return Err(ServiceError::Invalid(
                    "lankong config requires api_token and album_ids",
                ));
            }
        }
        SourceType::ApiGet | SourceType::ApiPost => {
            let c: ApiConfig = serde_json::from_str(config).map_err(bad)?;
            if !c.url.starts_with("http://") && !c.url.starts_with("https://") {
                return Err(ServiceError::Invalid("api config requires an http(s) url"));
            }
        }
        SourceType::Endpoint => {
            let c: EndpointRefConfig = serde_json::from_str(config).map_err(bad)?;
            if c.endpoint_ids.is_empty() {
                return Err(ServiceError::Invalid(
                    "endpoint config requires endpoint_ids",
                ));
            }
        }
        SourceType::S3 => {
            let c: S3Config = serde_json::from_str(config).map_err(bad)?;
            if c.endpoint.trim().is_empty() || c.bucket_name.trim().is_empty() {
                return Err(ServiceError::Invalid(
                    "s3 config requires endpoint and bucket_name",
                ));
            }
        }
    }
    Ok(())
}

pub async fn list_for_endpoint(
    s: &Services,
    endpoint_id: i64,
) -> ServiceResult<Vec<DataSourceRow>> {
    Ok(sqlx::query_as(&format!(
        "{SELECT} WHERE endpoint_id = ? AND deleted_at IS NULL ORDER BY created_at DESC"
    ))
    .bind(endpoint_id)
    .fetch_all(&s.db)
    .await?)
}

pub async fn get(s: &Services, id: i64) -> ServiceResult<DataSourceRow> {
    sqlx::query_as(&format!("{SELECT} WHERE id = ? AND deleted_at IS NULL"))
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ServiceError::NotFound("data source not found"))
}

pub async fn create(
    s: &Services,
    endpoint_id: i64,
    input: SourceInput,
) -> ServiceResult<DataSourceRow> {
    let (name, kind, config) = prepare(s, &input).await?;
    super::endpoints::get(s, endpoint_id).await?;
    let now = dbtime::now();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO data_sources (endpoint_id, name, type, config, is_active, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(endpoint_id)
    .bind(&name)
    .bind(kind.as_str())
    .bind(&config)
    .bind(input.is_active)
    .bind(&now)
    .bind(&now)
    .fetch_one(&s.db)
    .await?;
    after_change(s, id, kind, &config, input.is_active).await?;
    get(s, id).await
}

pub async fn update(s: &Services, id: i64, input: SourceInput) -> ServiceResult<DataSourceRow> {
    let (name, kind, config) = prepare(s, &input).await?;
    let n = sqlx::query(
        "UPDATE data_sources SET name = ?, type = ?, config = ?, is_active = ?, updated_at = ?
         WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(&name)
    .bind(kind.as_str())
    .bind(&config)
    .bind(input.is_active)
    .bind(dbtime::now())
    .bind(id)
    .execute(&s.db)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(ServiceError::NotFound("data source not found"));
    }
    after_change(s, id, kind, &config, input.is_active).await?;
    get(s, id).await
}

pub async fn delete(s: &Services, id: i64) -> ServiceResult<()> {
    let n = sqlx::query("DELETE FROM data_sources WHERE id = ?")
        .bind(id)
        .execute(&s.db)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ServiceError::NotFound("data source not found"));
    }
    s.cache.invalidate(id);
    s.catalog.reload().await?;
    Ok(())
}

/// 立即重新拉取列表型数据源并等待完成; 实时类型无需同步, 直接返回
pub async fn sync(s: &Services, id: i64) -> ServiceResult<DataSourceRow> {
    let row = get(s, id).await?;
    let kind = row
        .source_type()
        .ok_or(ServiceError::Invalid("unsupported data source type"))?;
    if kind.is_realtime() {
        return Ok(row);
    }
    let urls = s
        .cache
        .load(row.id, kind, &row.config, true)
        .await
        .map_err(ServiceError::Upstream)?;
    if urls.is_empty() {
        return Err(ServiceError::Upstream(format!(
            "data source {id} returned no url"
        )));
    }
    get(s, id).await
}

/// 配置变更后: 旧缓存作废、快照重建, 启用的列表型数据源后台预热
async fn after_change(
    s: &Services,
    id: i64,
    kind: SourceType,
    config: &str,
    active: bool,
) -> ServiceResult<()> {
    s.cache.invalidate(id);
    s.catalog.reload().await?;
    if active && !kind.is_realtime() {
        preloader::spawn_refresh(s, id, kind, config.to_owned());
    }
    Ok(())
}
