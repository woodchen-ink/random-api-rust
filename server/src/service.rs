//! 业务服务层; [`Services`] 汇总全部服务, 作为 Axum 应用状态共享

pub mod auth;
pub mod browse;
pub mod call_stats;
pub mod catalog;
pub mod connections;
pub mod domain_stats;
pub mod endpoints;
pub mod error;
pub mod fetch;
pub mod metrics;
pub mod preloader;
pub mod random;
pub mod rules;
pub mod settings;
pub mod sources;
pub mod sync_progress;
pub mod url_cache;

use std::sync::Arc;
use std::time::Duration;

use sqlx::SqlitePool;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::config::Config;

pub struct Services {
    pub cfg: Arc<Config>,
    pub db: SqlitePool,
    /// 共享的出站 HTTP 客户端 (后台浏览上游相册 / 目录等)
    pub http: reqwest::Client,
    pub settings: Arc<Settings>,
    pub catalog: Arc<catalog::Catalog>,
    pub cache: url_cache::UrlCache,
    pub resolver: random::Resolver,
    pub domain_stats: Arc<domain_stats::DomainStats>,
    pub call_stats: Arc<call_stats::CallStats>,
    pub metrics: metrics::Metrics,
    pub auth: auth::Auth,
    /// 后台任务 (预加载、定时刷新) 统一挂在这里, 停机时等待其结束
    pub tasks: TaskTracker,
    pub shutdown: CancellationToken,
}

use settings::Settings;

impl Services {
    pub async fn new(cfg: Arc<Config>, db: SqlitePool) -> anyhow::Result<Arc<Self>> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("random-api/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(90))
            .build()?;

        let settings = Arc::new(Settings::new(db.clone()));
        let catalog = Arc::new(catalog::Catalog::new(db.clone()));
        catalog.reload().await?;
        let cache = url_cache::UrlCache::new(
            db.clone(),
            http.clone(),
            settings.clone(),
            cfg.data_dir.join("url-cache.json"),
        );
        let list_sources: Vec<(i64, String)> = sqlx::query_as(
            "SELECT id, config FROM data_sources
             WHERE deleted_at IS NULL AND is_active = 1 AND type IN ('manual', 'lankong', 's3')",
        )
        .fetch_all(&db)
        .await?;
        let restored = cache.restore(&list_sources).await;
        tracing::info!(
            restored,
            total = list_sources.len(),
            "url cache restored from disk"
        );
        let resolver = random::Resolver::new(catalog.clone(), cache.clone(), http.clone());
        let domain_stats = Arc::new(domain_stats::DomainStats::new(db.clone()));
        domain_stats.reload_blocked().await?;
        let call_stats = Arc::new(call_stats::CallStats::load(cfg.data_dir.join("stats.json")));
        let auth = auth::Auth::new(cfg.clone(), http.clone());

        Ok(Arc::new(Self {
            cfg,
            db,
            http,
            settings,
            catalog,
            cache,
            resolver,
            domain_stats,
            call_stats,
            metrics: metrics::Metrics::new(),
            auth,
            tasks: TaskTracker::new(),
            shutdown: CancellationToken::new(),
        }))
    }
}
