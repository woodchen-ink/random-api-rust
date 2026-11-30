//! 列表型数据源的预加载与定期刷新

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use super::Services;
use crate::model::{DataSourceRow, SourceType};
use crate::pkg::dbtime;

const CONCURRENCY: usize = 5;
const CHECK_INTERVAL: Duration = Duration::from_secs(30 * 60);
const REFRESH_AFTER: chrono::Duration = chrono::Duration::hours(24);

/// 后台强制刷新单个数据源 (保存后预热用), 不阻塞调用方
pub fn spawn_refresh(s: &Services, id: i64, kind: SourceType, config: String) {
    let cache = s.cache.clone();
    s.tasks.spawn(async move {
        if let Err(e) = cache.load(id, kind, &config, true).await {
            tracing::warn!(source_id = id, error = %e, "preload data source failed");
        }
    });
}

/// 启动后立即检查一次, 之后每 30 分钟检查: 未缓存的拉取, 兰空 / S3 超过 24 小时的重新拉取
pub fn spawn_periodic(s: Arc<Services>) {
    let tracker = s.tasks.clone();
    tracker.spawn(async move {
        let mut tick = tokio::time::interval(CHECK_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = s.shutdown.cancelled() => return,
                _ = tick.tick() => check_once(&s).await,
            }
        }
    });
}

async fn check_once(s: &Arc<Services>) {
    let rows: Vec<DataSourceRow> = match sqlx::query_as(
        "SELECT id, endpoint_id, name, type, config, is_active, last_sync, created_at, updated_at
         FROM data_sources WHERE deleted_at IS NULL AND is_active = 1",
    )
    .fetch_all(&s.db)
    .await
    {
        Ok(r) => r,
        Err(e) => {
            tracing::error!(error = %e, "preloader list data sources failed");
            return;
        }
    };

    let now = Utc::now();
    let due: Vec<(DataSourceRow, SourceType, bool)> = rows
        .into_iter()
        .filter_map(|r| {
            let kind = r.source_type().filter(|k| !k.is_realtime())?;
            let cached = s.cache.get(r.id).is_some_and(|l| !l.is_empty());
            let stale = kind.needs_periodic_refresh()
                && r.last_sync
                    .as_deref()
                    .and_then(dbtime::parse)
                    .is_none_or(|t| now - t > REFRESH_AFTER);
            (!cached || stale).then_some((r, kind, cached))
        })
        .collect();
    if due.is_empty() {
        return;
    }
    tracing::info!(count = due.len(), "refreshing data sources");

    let sem = Arc::new(Semaphore::new(CONCURRENCY));
    let mut set = JoinSet::new();
    for (row, kind, cached) in due {
        let cache = s.cache.clone();
        let sem = sem.clone();
        set.spawn(async move {
            let Ok(_permit) = sem.acquire().await else {
                return;
            };
            // 已有缓存说明是到期刷新, 需要强制; 未缓存走普通加载即可 (同样会拉取)
            if let Err(e) = cache.load(row.id, kind, &row.config, cached).await {
                tracing::warn!(source_id = row.id, error = %e, "refresh data source failed");
            }
        });
    }
    tokio::select! {
        _ = s.shutdown.cancelled() => set.abort_all(),
        _ = async { while set.join_next().await.is_some() {} } => {}
    }
}
