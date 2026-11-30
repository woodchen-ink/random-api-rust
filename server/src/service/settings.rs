//! `configs` 表的键值配置, 读带短缓存, 写后立即失效

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use sqlx::SqlitePool;

use crate::pkg::dbtime;

pub const HOMEPAGE_CONTENT: &str = "homepage_content";
pub const LANKONG_MAX_RETRIES: &str = "lankong_max_retries";
pub const DEFAULT_HOMEPAGE: &str = "# 欢迎使用随机API服务\n\n这是一个可配置的随机API服务。";

/// 不允许在通用配置页删除的键
pub const PROTECTED_KEYS: &[&str] = &[HOMEPAGE_CONTENT];

const CACHE_TTL: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ConfigRow {
    pub key: String,
    pub value: Option<String>,
    #[sqlx(rename = "type")]
    pub kind: Option<String>,
    pub updated_at: Option<String>,
}

pub struct Settings {
    db: SqlitePool,
    cache: Mutex<HashMap<String, (Option<String>, Instant)>>,
}

impl Settings {
    pub fn new(db: SqlitePool) -> Self {
        Self {
            db,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// 读取配置; 不存在返回 `None`
    pub async fn get(&self, key: &str) -> Result<Option<String>, sqlx::Error> {
        if let Some(v) = self.cached(key) {
            return Ok(v);
        }
        let value: Option<Option<String>> =
            sqlx::query_scalar("SELECT value FROM configs WHERE key = ?")
                .bind(key)
                .fetch_optional(&self.db)
                .await?;
        let value = value.flatten();
        if let Ok(mut c) = self.cache.lock() {
            c.insert(key.to_owned(), (value.clone(), Instant::now()));
        }
        Ok(value)
    }

    pub async fn get_or(&self, key: &str, default: &str) -> String {
        match self.get(key).await {
            Ok(Some(v)) if !v.is_empty() => v,
            Ok(_) => default.to_owned(),
            Err(e) => {
                tracing::error!(key, error = %e, "read config failed");
                default.to_owned()
            }
        }
    }

    pub async fn get_u32(&self, key: &str, default: u32) -> u32 {
        let raw = self.get_or(key, "").await;
        if raw.is_empty() {
            return default;
        }
        raw.trim().parse().unwrap_or_else(|_| {
            tracing::warn!(key, value = %raw, "config is not a valid integer, using default");
            default
        })
    }

    pub async fn set(&self, key: &str, value: &str, kind: &str) -> Result<(), sqlx::Error> {
        let now = dbtime::now();
        sqlx::query(
            "INSERT INTO configs (key, value, type, created_at, updated_at) VALUES (?, ?, ?, ?, ?)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value, type = excluded.type, updated_at = excluded.updated_at",
        )
        .bind(key)
        .bind(value)
        .bind(kind)
        .bind(&now)
        .bind(&now)
        .execute(&self.db)
        .await?;
        self.invalidate(key);
        Ok(())
    }

    pub async fn delete(&self, key: &str) -> Result<bool, sqlx::Error> {
        let n = sqlx::query("DELETE FROM configs WHERE key = ?")
            .bind(key)
            .execute(&self.db)
            .await?
            .rows_affected();
        self.invalidate(key);
        Ok(n > 0)
    }

    pub async fn list(&self) -> Result<Vec<ConfigRow>, sqlx::Error> {
        sqlx::query_as("SELECT key, value, type, updated_at FROM configs ORDER BY key")
            .fetch_all(&self.db)
            .await
    }

    fn cached(&self, key: &str) -> Option<Option<String>> {
        let c = self.cache.lock().ok()?;
        c.get(key)
            .filter(|(_, at)| at.elapsed() < CACHE_TTL)
            .map(|(v, _)| v.clone())
    }

    fn invalidate(&self, key: &str) {
        if let Ok(mut c) = self.cache.lock() {
            c.remove(key);
        }
    }
}
