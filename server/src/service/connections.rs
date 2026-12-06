//! 可复用的对接配置 (兰空图床 / S3 连接信息)。
//!
//! 数据源在 config 里用 `connection_id` 引用对接配置, 只保留自身参数 (相册 ID、目录、后缀);
//! 保存时把对接配置的连接字段合并写入数据源 config, 拉取逻辑与 Go 版都直接读完整 config, 无需感知引用。
//! 对接配置修改后同步改写所有引用它的数据源并后台重新拉取。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::Services;
use super::error::{ServiceError, ServiceResult};
use super::preloader;
use crate::model::SourceType;
use crate::pkg::dbtime;

/// 数据源 config 中引用对接配置的键
pub const REF_KEY: &str = "connection_id";

const LANKONG_KEYS: &[&str] = &["api_token", "base_url"];
const S3_KEYS: &[&str] = &[
    "endpoint",
    "bucket_name",
    "region",
    "access_key_id",
    "secret_access_key",
    "list_objects_version",
    "use_path_style",
    "remove_bucket",
    "custom_domain",
];

/// 对接配置提供给数据源的键 (snake_case, 与数据源 config 一致)
pub fn provided_keys(kind: SourceType) -> &'static [&'static str] {
    match kind {
        SourceType::Lankong => LANKONG_KEYS,
        SourceType::S3 => S3_KEYS,
        _ => &[],
    }
}

/// 对接配置内容; 新表专用, 以 camelCase JSON 存库并直接用于接口
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConnectionConfig {
    pub api_token: String,
    pub base_url: String,
    pub endpoint: String,
    pub bucket_name: String,
    pub region: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub list_objects_version: String,
    pub use_path_style: bool,
    pub remove_bucket: bool,
    pub custom_domain: String,
}

impl ConnectionConfig {
    pub(super) fn trimmed(mut self) -> Self {
        for f in [
            &mut self.api_token,
            &mut self.base_url,
            &mut self.endpoint,
            &mut self.bucket_name,
            &mut self.region,
            &mut self.access_key_id,
            &mut self.secret_access_key,
            &mut self.list_objects_version,
            &mut self.custom_domain,
        ] {
            *f = f.trim().to_owned();
        }
        self
    }

    pub fn secret(&self, kind: SourceType) -> &str {
        match kind {
            SourceType::Lankong => &self.api_token,
            SourceType::S3 => &self.secret_access_key,
            _ => "",
        }
    }

    fn set_secret(&mut self, kind: SourceType, v: String) {
        match kind {
            SourceType::Lankong => self.api_token = v,
            SourceType::S3 => self.secret_access_key = v,
            _ => {}
        }
    }

    /// 写入数据源 config 的字段 (snake_case)
    fn source_fields(&self, kind: SourceType) -> Vec<(&'static str, Value)> {
        match kind {
            SourceType::Lankong => vec![
                ("api_token", self.api_token.clone().into()),
                ("base_url", self.base_url.clone().into()),
            ],
            SourceType::S3 => vec![
                ("endpoint", self.endpoint.clone().into()),
                ("bucket_name", self.bucket_name.clone().into()),
                ("region", self.region.clone().into()),
                ("access_key_id", self.access_key_id.clone().into()),
                ("secret_access_key", self.secret_access_key.clone().into()),
                (
                    "list_objects_version",
                    if self.list_objects_version.is_empty() {
                        "v2".into()
                    } else {
                        self.list_objects_version.clone().into()
                    },
                ),
                ("use_path_style", self.use_path_style.into()),
                ("remove_bucket", self.remove_bucket.into()),
                ("custom_domain", self.custom_domain.clone().into()),
            ],
            _ => Vec::new(),
        }
    }

    /// 从数据源 config 提取连接字段, 用于导入
    fn from_source(kind: SourceType, c: &Map<String, Value>) -> Self {
        let s = |k: &str| {
            c.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let b = |k: &str| c.get(k).and_then(Value::as_bool).unwrap_or(false);
        match kind {
            SourceType::Lankong => Self {
                api_token: s("api_token"),
                base_url: s("base_url"),
                ..Self::default()
            },
            _ => Self {
                endpoint: s("endpoint"),
                bucket_name: s("bucket_name"),
                region: s("region"),
                access_key_id: s("access_key_id"),
                secret_access_key: s("secret_access_key"),
                list_objects_version: s("list_objects_version"),
                use_path_style: b("use_path_style"),
                remove_bucket: b("remove_bucket"),
                custom_domain: s("custom_domain"),
                ..Self::default()
            },
        }
        .trimmed()
    }

    /// 同类型下判断两份配置是否指向同一个连接
    fn identity(&self, kind: SourceType) -> String {
        match kind {
            SourceType::Lankong => format!("{}|{}", self.base_url, self.api_token),
            _ => format!(
                "{}|{}|{}|{}|{}",
                self.endpoint,
                self.bucket_name,
                self.access_key_id,
                self.custom_domain,
                self.use_path_style
            ),
        }
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ConnectionRow {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub config: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

impl ConnectionRow {
    pub fn source_type(&self) -> Option<SourceType> {
        SourceType::parse(&self.kind).filter(|k| matches!(k, SourceType::Lankong | SourceType::S3))
    }

    pub fn parsed(&self) -> ConnectionConfig {
        serde_json::from_str(&self.config).unwrap_or_default()
    }
}

pub struct ConnectionWithUsage {
    pub row: ConnectionRow,
    pub used_by: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionInput {
    pub name: String,
    pub kind: String,
    pub config: ConnectionConfig,
}

const SELECT: &str = "SELECT id, name, kind, config, created_at, updated_at FROM connections";

pub(super) fn parse_kind(raw: &str) -> ServiceResult<SourceType> {
    SourceType::parse(raw)
        .filter(|k| matches!(k, SourceType::Lankong | SourceType::S3))
        .ok_or(ServiceError::Invalid("unsupported connection kind"))
}

pub(super) fn validate(kind: SourceType, c: &ConnectionConfig) -> ServiceResult<()> {
    match kind {
        SourceType::Lankong if c.api_token.is_empty() => Err(ServiceError::Invalid(
            "lankong connection requires api_token",
        )),
        SourceType::S3
            if c.endpoint.is_empty()
                || c.bucket_name.is_empty()
                || c.access_key_id.is_empty()
                || c.secret_access_key.is_empty() =>
        {
            Err(ServiceError::Invalid(
                "s3 connection requires endpoint, bucket and keys",
            ))
        }
        _ => Ok(()),
    }
}

/// 数据源 config 中的引用 id
pub fn ref_id(config: &Map<String, Value>) -> Option<i64> {
    config
        .get(REF_KEY)
        .and_then(Value::as_i64)
        .filter(|id| *id > 0)
}

fn parse_map(raw: &str) -> Option<Map<String, Value>> {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(m)) => Some(m),
        _ => None,
    }
}

/// 数据源保存前调用: 引用了对接配置时把连接字段合并进 config, 否则原样返回
pub async fn resolve_source_config(
    s: &Services,
    kind: SourceType,
    raw: &str,
) -> ServiceResult<String> {
    if provided_keys(kind).is_empty() {
        return Ok(raw.to_owned());
    }
    let Some(mut map) = parse_map(raw) else {
        return Ok(raw.to_owned());
    };
    let Some(id) = ref_id(&map) else {
        map.remove(REF_KEY);
        return Ok(Value::Object(map).to_string());
    };
    let conn = get(s, id).await?;
    if conn.source_type() != Some(kind) {
        return Err(ServiceError::Invalid(
            "connection kind does not match data source type",
        ));
    }
    merge(&mut map, kind, &conn.parsed());
    Ok(Value::Object(map).to_string())
}

fn merge(map: &mut Map<String, Value>, kind: SourceType, c: &ConnectionConfig) {
    for (k, v) in c.source_fields(kind) {
        map.insert(k.to_owned(), v);
    }
}

/// 对外展示数据源时去掉由对接配置提供的字段 (含密钥), 表单只看到数据源自身参数
pub fn strip_for_view(kind: Option<SourceType>, raw: &str) -> (String, Option<i64>) {
    let Some(kind) = kind.filter(|k| !provided_keys(*k).is_empty()) else {
        return (raw.to_owned(), None);
    };
    let Some(mut map) = parse_map(raw) else {
        return (raw.to_owned(), None);
    };
    let Some(id) = ref_id(&map) else {
        return (raw.to_owned(), None);
    };
    for k in provided_keys(kind) {
        map.remove(*k);
    }
    (Value::Object(map).to_string(), Some(id))
}

async fn usage(s: &Services) -> Result<HashMap<i64, i64>, sqlx::Error> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT CAST(json_extract(config, '$.connection_id') AS INTEGER) AS cid, COUNT(*)
         FROM data_sources
         WHERE deleted_at IS NULL AND type IN ('lankong', 's3') AND json_valid(config)
           AND json_extract(config, '$.connection_id') IS NOT NULL
         GROUP BY cid",
    )
    .fetch_all(&s.db)
    .await?;
    Ok(rows.into_iter().collect())
}

pub async fn list(s: &Services) -> ServiceResult<Vec<ConnectionWithUsage>> {
    let rows: Vec<ConnectionRow> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} ORDER BY kind, name")))
            .fetch_all(&s.db)
            .await?;
    let used = usage(s).await?;
    Ok(rows
        .into_iter()
        .map(|row| ConnectionWithUsage {
            used_by: used.get(&row.id).copied().unwrap_or(0),
            row,
        })
        .collect())
}

pub async fn get(s: &Services, id: i64) -> ServiceResult<ConnectionRow> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE id = ?")))
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ServiceError::NotFound("connection not found"))
}

async fn get_with_usage(s: &Services, id: i64) -> ServiceResult<ConnectionWithUsage> {
    let row = get(s, id).await?;
    let used_by = usage(s).await?.get(&id).copied().unwrap_or(0);
    Ok(ConnectionWithUsage { row, used_by })
}

pub async fn create(s: &Services, input: ConnectionInput) -> ServiceResult<ConnectionWithUsage> {
    let name = input.name.trim().to_owned();
    if name.is_empty() {
        return Err(ServiceError::Invalid("name is required"));
    }
    let kind = parse_kind(&input.kind)?;
    let config = input.config.trimmed();
    validate(kind, &config)?;
    let id = insert(s, &name, kind, &config).await?;
    get_with_usage(s, id).await
}

async fn insert(
    s: &Services,
    name: &str,
    kind: SourceType,
    config: &ConnectionConfig,
) -> ServiceResult<i64> {
    let now = dbtime::now();
    sqlx::query_scalar(
        "INSERT INTO connections (name, kind, config, created_at, updated_at) VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(name)
    .bind(kind.as_str())
    .bind(serde_json::to_string(config).unwrap_or_default())
    .bind(&now)
    .bind(&now)
    .fetch_one(&s.db)
    .await
    .map_err(|e| ServiceError::from_write(e, "connection name already exists"))
}

/// 更新对接配置; 密钥留空表示沿用原值。成功后改写所有引用它的数据源
pub async fn update(
    s: &Services,
    id: i64,
    input: ConnectionInput,
) -> ServiceResult<ConnectionWithUsage> {
    let current = get(s, id).await?;
    let kind = current
        .source_type()
        .ok_or(ServiceError::Invalid("unsupported connection kind"))?;
    if parse_kind(&input.kind)? != kind {
        return Err(ServiceError::Invalid("connection kind cannot be changed"));
    }
    let name = input.name.trim().to_owned();
    if name.is_empty() {
        return Err(ServiceError::Invalid("name is required"));
    }
    let mut config = input.config.trimmed();
    if config.secret(kind).is_empty() {
        config.set_secret(kind, current.parsed().secret(kind).to_owned());
    }
    validate(kind, &config)?;
    sqlx::query("UPDATE connections SET name = ?, config = ?, updated_at = ? WHERE id = ?")
        .bind(&name)
        .bind(serde_json::to_string(&config).unwrap_or_default())
        .bind(dbtime::now())
        .bind(id)
        .execute(&s.db)
        .await
        .map_err(|e| ServiceError::from_write(e, "connection name already exists"))?;
    propagate(s, id, kind, &config).await?;
    get_with_usage(s, id).await
}

/// 把对接配置的最新连接字段写入所有引用它的数据源, 并后台重新拉取
async fn propagate(
    s: &Services,
    id: i64,
    kind: SourceType,
    config: &ConnectionConfig,
) -> ServiceResult<()> {
    let rows: Vec<(i64, String, bool)> = sqlx::query_as(
        "SELECT id, config, is_active FROM data_sources
         WHERE deleted_at IS NULL AND type = ? AND json_valid(config)
           AND CAST(json_extract(config, '$.connection_id') AS INTEGER) = ?",
    )
    .bind(kind.as_str())
    .bind(id)
    .fetch_all(&s.db)
    .await?;
    if rows.is_empty() {
        return Ok(());
    }
    let now = dbtime::now();
    let mut refreshed = Vec::new();
    let mut tx = s.db.begin().await?;
    for (source_id, raw, active) in rows {
        let Some(mut map) = parse_map(&raw) else {
            continue;
        };
        merge(&mut map, kind, config);
        let new_config = Value::Object(map).to_string();
        sqlx::query("UPDATE data_sources SET config = ?, updated_at = ? WHERE id = ?")
            .bind(&new_config)
            .bind(&now)
            .bind(source_id)
            .execute(&mut *tx)
            .await?;
        refreshed.push((source_id, new_config, active));
    }
    tx.commit().await?;
    s.catalog.reload().await?;
    for (source_id, new_config, active) in refreshed {
        s.cache.invalidate(source_id);
        if active {
            preloader::spawn_refresh(s, source_id, kind, new_config);
        }
    }
    Ok(())
}

pub async fn delete(s: &Services, id: i64) -> ServiceResult<()> {
    let c = get_with_usage(s, id).await?;
    if c.used_by > 0 {
        return Err(ServiceError::Conflict("connection is used by data sources"));
    }
    sqlx::query("DELETE FROM connections WHERE id = ?")
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(())
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub created: usize,
    pub linked: usize,
}

/// 从未引用对接配置的兰空 / S3 数据源中提取连接信息: 相同连接归并为一个对接配置 (已存在相同的直接复用),
/// 并把这些数据源改为引用它。数据源实际生效的配置不变, 无需重新拉取
pub async fn import_from_sources(s: &Services) -> ServiceResult<ImportResult> {
    let sources: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT id, type, config FROM data_sources WHERE deleted_at IS NULL AND type IN ('lankong', 's3') ORDER BY id",
    )
    .fetch_all(&s.db)
    .await?;
    let existing: Vec<ConnectionRow> = sqlx::query_as(SELECT).fetch_all(&s.db).await?;

    let mut by_identity: HashMap<(SourceType, String), i64> = HashMap::new();
    let mut names: std::collections::HashSet<String> =
        existing.iter().map(|c| c.name.clone()).collect();
    for c in &existing {
        if let Some(kind) = c.source_type() {
            by_identity.insert((kind, c.parsed().identity(kind)), c.id);
        }
    }

    let mut result = ImportResult::default();
    let now = dbtime::now();
    for (source_id, kind_raw, raw) in sources {
        let Some(kind) = SourceType::parse(&kind_raw) else {
            continue;
        };
        let Some(mut map) = parse_map(&raw) else {
            continue;
        };
        if ref_id(&map).is_some() {
            continue;
        }
        let conn = ConnectionConfig::from_source(kind, &map);
        if validate(kind, &conn).is_err() {
            continue;
        }
        let key = (kind, conn.identity(kind));
        let conn_id = match by_identity.get(&key) {
            Some(id) => *id,
            None => {
                let name = unique_name(&mut names, &default_name(kind, &conn));
                let id = insert(s, &name, kind, &conn).await?;
                by_identity.insert(key, id);
                result.created += 1;
                id
            }
        };
        map.insert(REF_KEY.to_owned(), conn_id.into());
        sqlx::query("UPDATE data_sources SET config = ?, updated_at = ? WHERE id = ?")
            .bind(Value::Object(map).to_string())
            .bind(&now)
            .bind(source_id)
            .execute(&s.db)
            .await?;
        result.linked += 1;
    }
    if result.linked > 0 {
        s.catalog.reload().await?;
    }
    Ok(result)
}

fn default_name(kind: SourceType, c: &ConnectionConfig) -> String {
    let host = |u: &str| {
        url::Url::parse(u)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
    };
    match kind {
        SourceType::Lankong => format!(
            "兰空 · {}",
            host(&c.base_url).unwrap_or_else(|| "img.czl.net".into())
        ),
        _ => format!("S3 · {}", c.bucket_name),
    }
}

fn unique_name(taken: &mut std::collections::HashSet<String>, base: &str) -> String {
    let mut name = base.to_owned();
    let mut n = 2;
    while taken.contains(&name) {
        name = format!("{base} ({n})");
        n += 1;
    }
    taken.insert(name.clone());
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_and_merge() {
        let conn = ConnectionConfig {
            api_token: "tok".into(),
            base_url: "https://img.example.com/api/v1/images".into(),
            ..ConnectionConfig::default()
        };
        let mut map = parse_map(r#"{"connection_id":3,"album_ids":["1"]}"#).unwrap();
        merge(&mut map, SourceType::Lankong, &conn);
        assert_eq!(map["api_token"], "tok");
        assert_eq!(map["album_ids"][0], "1");

        let (view, id) = strip_for_view(Some(SourceType::Lankong), &Value::Object(map).to_string());
        assert_eq!(id, Some(3));
        assert!(!view.contains("tok"));
        assert!(view.contains("album_ids"));

        let (raw, id) = strip_for_view(Some(SourceType::Lankong), r#"{"api_token":"x"}"#);
        assert_eq!(id, None);
        assert!(raw.contains("api_token"));
    }

    #[test]
    fn names() {
        let mut taken = std::collections::HashSet::from(["S3 · a".to_owned()]);
        assert_eq!(unique_name(&mut taken, "S3 · a"), "S3 · a (2)");
        assert_eq!(unique_name(&mut taken, "S3 · a"), "S3 · a (3)");
    }
}
