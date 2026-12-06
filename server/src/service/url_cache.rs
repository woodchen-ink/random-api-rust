//! 列表型数据源 (兰空 / S3 / 手动) 的 URL 缓存。
//!
//! - 内存缓存永久有效, 只在数据源变更、手动同步或定期刷新时更新
//! - 同一数据源的拉取串行执行 (单数据源一把异步锁); 拉取放在独立任务里, 调用方超时也不会打断
//! - 每次成功拉取后落盘到 `<data_dir>/url-cache.json`, 启动时按配置摘要恢复 (配置没变才用), 重启无需重新拉取

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use tokio::sync::Mutex as AsyncMutex;

use super::fetch;
use super::settings::{LANKONG_MAX_RETRIES, Settings};
use super::sync_progress::{Reporter, SyncProgress, SyncTracker};
use crate::model::SourceType;
use crate::pkg::dbtime;

pub type UrlList = Arc<Vec<String>>;

#[derive(Clone)]
struct Entry {
    /// 生成该列表时的数据源配置摘要
    config_hash: String,
    urls: UrlList,
}

#[derive(Serialize, Deserialize)]
struct DiskEntry {
    config_hash: String,
    urls: Vec<String>,
}

#[derive(Clone)]
pub struct UrlCache {
    inner: Arc<Inner>,
}

struct Inner {
    db: SqlitePool,
    http: reqwest::Client,
    settings: Arc<Settings>,
    disk_path: PathBuf,
    lists: Mutex<HashMap<i64, Entry>>,
    /// 每个数据源一把异步锁, 同一数据源的拉取串行执行, 后发起的强制刷新一定在旧拉取之后落盘
    inflight: Mutex<HashMap<i64, Arc<AsyncMutex<()>>>>,
    /// 正在后台预热的数据源, 避免冷启动期间每个请求都派生一个任务
    warming: Mutex<HashSet<i64>>,
    /// 落盘串行化, 并发拉取完成时不会交错写同一个文件
    disk_lock: AsyncMutex<()>,
    /// 各数据源最近一次拉取的进度
    progress: SyncTracker,
}

/// 数据源配置摘要; 配置变了旧列表就不再可用
pub fn config_hash(config: &str) -> String {
    hex::encode(&Sha256::digest(config.as_bytes())[..12])
}

impl UrlCache {
    pub fn new(
        db: SqlitePool,
        http: reqwest::Client,
        settings: Arc<Settings>,
        disk_path: PathBuf,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                db,
                http,
                settings,
                disk_path,
                lists: Mutex::new(HashMap::new()),
                inflight: Mutex::new(HashMap::new()),
                warming: Mutex::new(HashSet::new()),
                disk_lock: AsyncMutex::new(()),
                progress: SyncTracker::default(),
            }),
        }
    }

    pub fn get(&self, source_id: i64) -> Option<UrlList> {
        self.inner
            .lists
            .lock()
            .ok()?
            .get(&source_id)
            .map(|e| e.urls.clone())
    }

    pub fn len_of(&self, source_id: i64) -> Option<usize> {
        self.get(source_id).map(|l| l.len())
    }

    pub fn invalidate(&self, source_id: i64) {
        if let Ok(mut m) = self.inner.lists.lock() {
            m.remove(&source_id);
        }
    }

    /// 数据源删除后清掉其缓存与同步进度
    pub fn forget(&self, source_id: i64) {
        self.invalidate(source_id);
        self.inner.progress.forget(source_id);
    }

    /// 各数据源最近一次拉取的进度 (含正在进行的)
    pub fn progress(&self) -> Vec<SyncProgress> {
        self.inner.progress.snapshot()
    }

    /// 数据源是否正在拉取
    pub fn syncing(&self, source_id: i64) -> bool {
        self.inner.progress.running(source_id)
    }

    /// 后台强制重新拉取, 不等待结果; 进度与结果见 [`Self::progress`]
    pub fn refresh(&self, source_id: i64, kind: SourceType, config: &str) {
        let this = self.clone();
        let config = config.to_owned();
        tokio::spawn(async move {
            if let Err(e) = this.load(source_id, kind, &config, true).await {
                tracing::warn!(source_id, error = %e, "refresh data source failed");
            }
        });
    }

    /// 缓存条目数与 URL 总数, 用于健康检查
    pub fn stats(&self) -> (usize, usize) {
        self.inner
            .lists
            .lock()
            .map(|m| (m.len(), m.values().map(|e| e.urls.len()).sum()))
            .unwrap_or_default()
    }

    /// 启动时从磁盘恢复; `sources` 为当前有效的 (id, config), 只恢复配置摘要一致的条目
    pub async fn restore(&self, sources: &[(i64, String)]) -> usize {
        let bytes = match tokio::fs::read(&self.inner.disk_path).await {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return 0,
            Err(e) => {
                tracing::warn!(error = %e, "read url cache file failed");
                return 0;
            }
        };
        let disk: HashMap<i64, DiskEntry> = match serde_json::from_slice(&bytes) {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!(error = %e, "url cache file is corrupt, ignored");
                return 0;
            }
        };
        let mut restored = 0;
        if let Ok(mut m) = self.inner.lists.lock() {
            for (id, config) in sources {
                let Some(d) = disk.get(id) else { continue };
                if d.urls.is_empty() || d.config_hash != config_hash(config) {
                    continue;
                }
                m.insert(
                    *id,
                    Entry {
                        config_hash: d.config_hash.clone(),
                        urls: Arc::new(d.urls.clone()),
                    },
                );
                restored += 1;
            }
        }
        restored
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

    /// 后台加载未缓存的数据源, 不等待结果; 同一数据源同时只预热一次
    pub fn warm(&self, source_id: i64, kind: SourceType, config: &str) {
        if self.get(source_id).is_some() {
            return;
        }
        let first = self
            .inner
            .warming
            .lock()
            .map(|mut w| w.insert(source_id))
            .unwrap_or(false);
        if !first {
            return;
        }
        let this = self.clone();
        let config = config.to_owned();
        tokio::spawn(async move {
            if let Err(e) = this.load(source_id, kind, &config, false).await {
                tracing::warn!(source_id, error = %e, "warm data source failed");
            }
            if let Ok(mut w) = this.inner.warming.lock() {
                w.remove(&source_id);
            }
        });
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
        let _guard = gate.lock().await;
        // 普通读取: 排队期间可能已被其它请求填好, 直接复用。
        // 强制刷新不复用: 排队中完成的那次可能用的是修改前的配置
        if !force && let Some(list) = self.get(source_id) {
            return Ok(list);
        }

        let started = std::time::Instant::now();
        let rep = self.inner.progress.start(source_id);
        let result = self.fetch(kind, config, &rep).await;
        rep.finish(result.as_ref().map(Vec::len).map_err(String::as_str));
        let urls = result?;
        tracing::info!(
            source_id,
            kind = kind.as_str(),
            count = urls.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "data source fetched"
        );
        let list = Arc::new(urls);
        if !list.is_empty() {
            if let Ok(mut m) = self.inner.lists.lock() {
                m.insert(
                    source_id,
                    Entry {
                        config_hash: config_hash(config),
                        urls: list.clone(),
                    },
                );
            }
            self.persist().await;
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

    /// 整份缓存写盘 (临时文件 + 改名); 失败只记日志, 不影响服务
    async fn persist(&self) {
        let _guard = self.inner.disk_lock.lock().await;
        let snapshot: HashMap<i64, DiskEntry> = match self.inner.lists.lock() {
            Ok(m) => m
                .iter()
                .map(|(id, e)| {
                    (
                        *id,
                        DiskEntry {
                            config_hash: e.config_hash.clone(),
                            urls: e.urls.as_ref().clone(),
                        },
                    )
                })
                .collect(),
            Err(_) => return,
        };
        let bytes = match serde_json::to_vec(&snapshot) {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(error = %e, "encode url cache failed");
                return;
            }
        };
        let tmp = self.inner.disk_path.with_extension("json.tmp");
        let result = async {
            tokio::fs::write(&tmp, &bytes).await?;
            tokio::fs::rename(&tmp, &self.inner.disk_path).await
        }
        .await;
        if let Err(e) = result {
            tracing::warn!(error = %e, "write url cache file failed");
        }
    }

    async fn fetch(
        &self,
        kind: SourceType,
        config: &str,
        rep: &Reporter,
    ) -> fetch::FetchResult<Vec<String>> {
        let http = &self.inner.http;
        match kind {
            SourceType::Manual => {
                let urls = fetch::manual::parse(config);
                rep.page(1, 1, urls.len());
                Ok(urls)
            }
            SourceType::Lankong => {
                let retries = self.inner.settings.get_u32(LANKONG_MAX_RETRIES, 7).await;
                fetch::lankong::fetch(http, config, retries, rep).await
            }
            SourceType::S3 => fetch::s3::fetch(http, config, rep).await,
            SourceType::ApiGet | SourceType::ApiPost | SourceType::Endpoint => {
                Err(format!("{} is realtime, not cacheable", kind.as_str()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn restore_only_matching_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("url-cache.json");
        let disk = serde_json::json!({
            "1": {"config_hash": config_hash("a"), "urls": ["u1", "u2"]},
            "2": {"config_hash": config_hash("old"), "urls": ["x"]},
        });
        std::fs::write(&path, disk.to_string()).unwrap();

        let db = SqlitePool::connect_lazy("sqlite::memory:").unwrap();
        let settings = Arc::new(Settings::new(db.clone()));
        let cache = UrlCache::new(db, reqwest::Client::new(), settings, path);
        let n = cache
            .restore(&[(1, "a".into()), (2, "new".into()), (3, "c".into())])
            .await;
        assert_eq!(n, 1);
        assert_eq!(cache.len_of(1), Some(2));
        assert!(cache.get(2).is_none());
    }
}
