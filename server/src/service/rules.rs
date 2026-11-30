//! URL 替换规则管理

use serde::Deserialize;

use super::Services;
use super::error::{ServiceError, ServiceResult};
use crate::model::UrlRuleRow;
use crate::pkg::dbtime;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleInput {
    pub name: String,
    /// 为空表示全局规则, 对所有端点生效
    #[serde(default)]
    pub endpoint_id: Option<i64>,
    pub from_url: String,
    pub to_url: String,
    #[serde(default = "default_true")]
    pub is_active: bool,
}

fn default_true() -> bool {
    true
}

/// 规则行附带所属端点名称, 列表直接展示
#[derive(Debug, sqlx::FromRow)]
pub struct RuleWithEndpoint {
    #[sqlx(flatten)]
    pub rule: UrlRuleRow,
    pub endpoint_name: Option<String>,
}

async fn validate(s: &Services, input: &RuleInput) -> ServiceResult<Option<i64>> {
    if input.name.trim().is_empty() {
        return Err(ServiceError::Invalid("name is required"));
    }
    if input.from_url.is_empty() {
        return Err(ServiceError::Invalid("fromUrl is required"));
    }
    let endpoint_id = input.endpoint_id.filter(|id| *id > 0);
    if let Some(id) = endpoint_id {
        super::endpoints::get(s, id).await?;
    }
    Ok(endpoint_id)
}

pub async fn list(s: &Services) -> ServiceResult<Vec<RuleWithEndpoint>> {
    Ok(sqlx::query_as(
        "SELECT r.id, r.endpoint_id, r.name, r.from_url, r.to_url, r.is_active, r.created_at, r.updated_at,
                e.name AS endpoint_name
         FROM url_replace_rules r
         LEFT JOIN api_endpoints e ON e.id = r.endpoint_id AND e.deleted_at IS NULL
         WHERE r.deleted_at IS NULL ORDER BY r.created_at DESC",
    )
    .fetch_all(&s.db)
    .await?)
}

async fn get(s: &Services, id: i64) -> ServiceResult<RuleWithEndpoint> {
    sqlx::query_as(
        "SELECT r.id, r.endpoint_id, r.name, r.from_url, r.to_url, r.is_active, r.created_at, r.updated_at,
                e.name AS endpoint_name
         FROM url_replace_rules r
         LEFT JOIN api_endpoints e ON e.id = r.endpoint_id AND e.deleted_at IS NULL
         WHERE r.id = ? AND r.deleted_at IS NULL",
    )
    .bind(id)
    .fetch_optional(&s.db)
    .await?
    .ok_or(ServiceError::NotFound("rule not found"))
}

pub async fn create(s: &Services, input: RuleInput) -> ServiceResult<RuleWithEndpoint> {
    let endpoint_id = validate(s, &input).await?;
    let now = dbtime::now();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO url_replace_rules (endpoint_id, name, from_url, to_url, is_active, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(endpoint_id)
    .bind(input.name.trim())
    .bind(&input.from_url)
    .bind(&input.to_url)
    .bind(input.is_active)
    .bind(&now)
    .bind(&now)
    .fetch_one(&s.db)
    .await?;
    s.catalog.reload().await?;
    get(s, id).await
}

pub async fn update(s: &Services, id: i64, input: RuleInput) -> ServiceResult<RuleWithEndpoint> {
    let endpoint_id = validate(s, &input).await?;
    let n = sqlx::query(
        "UPDATE url_replace_rules SET endpoint_id = ?, name = ?, from_url = ?, to_url = ?, is_active = ?, updated_at = ?
         WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(endpoint_id)
    .bind(input.name.trim())
    .bind(&input.from_url)
    .bind(&input.to_url)
    .bind(input.is_active)
    .bind(dbtime::now())
    .bind(id)
    .execute(&s.db)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(ServiceError::NotFound("rule not found"));
    }
    s.catalog.reload().await?;
    get(s, id).await
}

pub async fn delete(s: &Services, id: i64) -> ServiceResult<()> {
    let n = sqlx::query("DELETE FROM url_replace_rules WHERE id = ?")
        .bind(id)
        .execute(&s.db)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ServiceError::NotFound("rule not found"));
    }
    s.catalog.reload().await?;
    Ok(())
}
