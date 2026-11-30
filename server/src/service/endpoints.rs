//! 端点管理 (后台 CRUD 与排序)

use std::collections::HashMap;

use serde::Deserialize;

use super::Services;
use super::error::{ServiceError, ServiceResult};
use crate::model::{DataSourceRow, EndpointRow};
use crate::pkg::dbtime;

/// 不能作为端点路径的前缀, 否则会与接口、后台页面或前端静态资源冲突
const RESERVED_PREFIXES: &[&str] = &[
    "api",
    "admin",
    "assets",
    "__spa-fallback.html",
    "favicon.ico",
];

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndpointInput {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub is_active: bool,
    #[serde(default = "default_true")]
    pub show_on_homepage: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SortItem {
    pub id: i64,
    pub sort_order: i64,
}

pub struct EndpointWithSources {
    pub endpoint: EndpointRow,
    pub sources: Vec<DataSourceRow>,
}

/// 规范化端点路径: 去首尾空白与斜杠; 只允许字母数字与 `-_./`, 不能命中保留前缀
pub fn normalize_url(raw: &str) -> ServiceResult<String> {
    let url = raw.trim().trim_matches('/').to_owned();
    if url.is_empty() {
        return Err(ServiceError::Invalid("url is required"));
    }
    if !url
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
        || url.contains("//")
        || url.split('/').any(|seg| seg == "." || seg == "..")
    {
        return Err(ServiceError::Invalid(
            "url may only contain letters, digits, - _ . /",
        ));
    }
    let first = url
        .split('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if RESERVED_PREFIXES.contains(&first.as_str()) {
        return Err(ServiceError::Invalid("url uses a reserved prefix"));
    }
    Ok(url)
}

fn validate(input: &EndpointInput) -> ServiceResult<(String, String)> {
    let name = input.name.trim().to_owned();
    if name.is_empty() {
        return Err(ServiceError::Invalid("name is required"));
    }
    Ok((name, normalize_url(&input.url)?))
}

pub async fn list(s: &Services) -> ServiceResult<Vec<EndpointWithSources>> {
    let endpoints: Vec<EndpointRow> = sqlx::query_as(
        "SELECT id, name, url, description, is_active, show_on_homepage, sort_order, created_at, updated_at
         FROM api_endpoints WHERE deleted_at IS NULL ORDER BY sort_order ASC, created_at DESC",
    )
    .fetch_all(&s.db)
    .await?;
    let sources: Vec<DataSourceRow> = sqlx::query_as(
        "SELECT id, endpoint_id, name, type, config, is_active, last_sync, created_at, updated_at
         FROM data_sources WHERE deleted_at IS NULL ORDER BY created_at DESC",
    )
    .fetch_all(&s.db)
    .await?;
    let mut by_ep: HashMap<i64, Vec<DataSourceRow>> = HashMap::new();
    for src in sources {
        by_ep.entry(src.endpoint_id).or_default().push(src);
    }
    Ok(endpoints
        .into_iter()
        .map(|e| EndpointWithSources {
            sources: by_ep.remove(&e.id).unwrap_or_default(),
            endpoint: e,
        })
        .collect())
}

pub async fn get(s: &Services, id: i64) -> ServiceResult<EndpointRow> {
    sqlx::query_as(
        "SELECT id, name, url, description, is_active, show_on_homepage, sort_order, created_at, updated_at
         FROM api_endpoints WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(id)
    .fetch_optional(&s.db)
    .await?
    .ok_or(ServiceError::NotFound("endpoint not found"))
}

pub async fn create(s: &Services, input: EndpointInput) -> ServiceResult<EndpointRow> {
    let (name, url) = validate(&input)?;
    let now = dbtime::now();
    // 新端点排在最后
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO api_endpoints (name, url, description, is_active, show_on_homepage, sort_order, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, (SELECT COALESCE(MAX(sort_order), 0) + 1 FROM api_endpoints WHERE deleted_at IS NULL), ?, ?)
         RETURNING id",
    )
    .bind(&name)
    .bind(&url)
    .bind(input.description.trim())
    .bind(input.is_active)
    .bind(input.show_on_homepage)
    .bind(&now)
    .bind(&now)
    .fetch_one(&s.db)
    .await
    .map_err(|e| ServiceError::from_write(e, "endpoint name or url already exists"))?;
    s.catalog.reload().await?;
    get(s, id).await
}

pub async fn update(s: &Services, id: i64, input: EndpointInput) -> ServiceResult<EndpointRow> {
    let (name, url) = validate(&input)?;
    let n = sqlx::query(
        "UPDATE api_endpoints SET name = ?, url = ?, description = ?, is_active = ?, show_on_homepage = ?, updated_at = ?
         WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(&name)
    .bind(&url)
    .bind(input.description.trim())
    .bind(input.is_active)
    .bind(input.show_on_homepage)
    .bind(dbtime::now())
    .bind(id)
    .execute(&s.db)
    .await
    .map_err(|e| ServiceError::from_write(e, "endpoint name or url already exists"))?
    .rows_affected();
    if n == 0 {
        return Err(ServiceError::NotFound("endpoint not found"));
    }
    s.catalog.reload().await?;
    get(s, id).await
}

/// 删除端点及其数据源、专属替换规则
pub async fn delete(s: &Services, id: i64) -> ServiceResult<()> {
    let source_ids: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM data_sources WHERE endpoint_id = ?")
            .bind(id)
            .fetch_all(&s.db)
            .await?;
    let mut tx = s.db.begin().await?;
    let n = sqlx::query("DELETE FROM api_endpoints WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ServiceError::NotFound("endpoint not found"));
    }
    sqlx::query("DELETE FROM data_sources WHERE endpoint_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM url_replace_rules WHERE endpoint_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    for sid in source_ids {
        s.cache.invalidate(sid);
    }
    s.catalog.reload().await?;
    Ok(())
}

pub async fn reorder(s: &Services, items: &[SortItem]) -> ServiceResult<()> {
    let mut tx = s.db.begin().await?;
    for it in items {
        sqlx::query("UPDATE api_endpoints SET sort_order = ? WHERE id = ? AND deleted_at IS NULL")
            .bind(it.sort_order)
            .bind(it.id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    s.catalog.reload().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_rules() {
        assert_eq!(normalize_url(" /pic/all/ ").unwrap(), "pic/all");
        assert!(normalize_url("api/x").is_err());
        assert!(normalize_url("Admin").is_err());
        assert!(normalize_url("a b").is_err());
        assert!(normalize_url("a/../b").is_err());
        assert!(normalize_url("").is_err());
        assert_eq!(normalize_url("video/v1.mp4").unwrap(), "video/v1.mp4");
    }
}
