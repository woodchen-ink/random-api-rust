//! 列表型数据源 (兰空 / S3 / 手动) 的 URL 内存缓存。
//!
//! 缓存永久有效, 只在数据源变更、手动同步或定期刷新时更新; 同一数据源的并发拉取合并为一次 (single-flight)。
//! 拉取放在独立任务里执行, 调用方超时取消也不会打断拉取, 结果照样写入缓存供下次使用。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use sqlx::SqlitePool;
use tokio::sync::Mutex as AsyncMutex;

use super::fetch;
use super::settings::{LANKONG_MAX_RETRIES, Settings};
use crate::model::SourceType;
use crate::pkg::dbtime;

pub type UrlList = Arc<Vec<String>>;

#[derive(Clone)]
pub struct UrlCache {
    inner: Arc<Inner>,
}

struct Inner {
    db: SqlitePool,
    http: reqwest::Client,
    settings: Arc<Settings>,
    lists: Mutex<HashMap<i64, UrlList>>,
    inflight: Mutex<HashMap<i64, Arc<Gate>>>,
}

/// 单个数据源的拉取闸门; `generation` 在每次成功拉取后递增, 用于识别排队期间已完成的刷新
#[derive(Default)]
struct Gate {
    lock: AsyncMutex<()>,
    generation: AtomicU64,
}

impl UrlCache {
    pub fn new(db: SqlitePool, http: reqwest::Client, settings: Arc<Settings>) -> Self {
        Self {
            inner: Arc::new(Inner {
                db,
                http,
                settings,
                lists: Mutex::new(HashMap::new()),
                inflight: Mutex::new(HashMap::new()),
            }),
        }
    }

    pub fn get(&self, source_id: i64) -> Option<UrlList> {
        self.inner.lists.lock().ok()?.get(&source_id).cloned()
    }

    pub fn len_of(&self, source_id: i64) -> Option<usize> {
        self.get(source_id).map(|l| l.len())
    }

    pub fn invalidate(&self, source_id: i64) {
        if let Ok(mut m) = self.inner.lists.lock() {
            m.remove(&source_id);
        }
    }

    /// 缓存条目数与 URL 总数, 用于健康检查
    pub fn stats(&self) -> (usize, usize) {
        self.inner
            .lists
            .lock()
            .map(|m| (m.len(), m.values().map(|l| l.len()).sum()))
            .unwrap_or_default()
    }

    /// 取列表; 未缓存或 `force` 时拉取。拉取在后台任务中执行, 本函数等待其结果
    pub async fn load(
        &self,
        source_id: i64,
        kind: SourceType,
        config: &str,
        force: bool,
    ) -> fetch::FetchResult<UrlList> {
        if !force && let Some(list) = self.get(source_id) {
            return Ok(list);
        }
        let this = self.clone();
        let config = config.to_owned();
        let task = tokio::spawn(async move {
            this.load_single_flight(source_id, kind, &config, force)
                .await
        });
        task.await.map_err(|e| format!("fetch task aborted: {e}"))?
    }

    async fn load_single_flight(
        &self,
        source_id: i64,
        kind: SourceType,
        config: &str,
        force: bool,
    ) -> fetch::FetchResult<UrlList> {
        let gate = {
            let mut m = self
                .inner
                .inflight
                .lock()
                .map_err(|_| "inflight lock poisoned")?;
            m.entry(source_id).or_default().clone()
        };
        let seen = gate.generation.load(Ordering::Acquire);
        let _guard = gate.lock.lock().await;
        // 排队期间其它请求可能已完成拉取: 普通读取直接用缓存; 强制刷新只在排队期间确有新结果时复用
        let refreshed_while_waiting = gate.generation.load(Ordering::Acquire) != seen;
        if (!force || refreshed_while_waiting)
            && let Some(list) = self.get(source_id)
        {
            return Ok(list);
        }

        let started = std::time::Instant::now();
        let urls = self.fetch(kind, config).await?;
        tracing::info!(
            source_id,
            kind = kind.as_str(),
            count = urls.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "data source fetched"
        );
        let list = Arc::new(urls);
        gate.generation.fetch_add(1, Ordering::Release);
        if !list.is_empty() {
            if let Ok(mut m) = self.inner.lists.lock() {
                m.insert(source_id, list.clone());
            }
            if let Err(e) = sqlx::query("UPDATE data_sources SET last_sync = ? WHERE id = ?")
                .bind(dbtime::now())
                .bind(source_id)
                .execute(&self.inner.db)
                .await
            {
                tracing::warn!(source_id, error = %e, "update last_sync failed");
            }
        }
        Ok(list)
    }

    async fn fetch(&self, kind: SourceType, config: &str) -> fetch::FetchResult<Vec<String>> {
        let http = &self.inner.http;
        match kind {
            SourceType::Manual => Ok(fetch::manual::parse(config)),
            SourceType::Lankong => {
                let retries = self.inner.settings.get_u32(LANKONG_MAX_RETRIES, 7).await;
                fetch::lankong::fetch(http, config, retries).await
            }
            SourceType::S3 => fetch::s3::fetch(http, config).await,
            SourceType::ApiGet | SourceType::ApiPost | SourceType::Endpoint => {
                Err(format!("{} is realtime, not cacheable", kind.as_str()))
            }
        }
    }
}
