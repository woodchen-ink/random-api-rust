//! 应用装配: 构建服务与路由、启动后台任务、有序停机

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use axum::Router;
use rust_web_utils::iputil::TrustedProxies;
use rust_web_utils::rrstatic::{Config as WebConfig, RRStatic};

use crate::config::Config;
use crate::handler::{AppState, seo};
use crate::middleware::rate_limit::RateLimiter;
use crate::service::{Services, preloader};
use crate::{database, router};

const STATS_SAVE_INTERVAL: Duration = Duration::from_secs(3);
const DOMAIN_FLUSH_INTERVAL: Duration = Duration::from_secs(60);
const DAILY: Duration = Duration::from_secs(24 * 3600);
const LIMITER_CLEANUP_INTERVAL: Duration = Duration::from_secs(300);

pub struct App {
    pub router: Router,
    pub services: Arc<Services>,
}

pub async fn build(cfg: Config) -> anyhow::Result<App> {
    let cfg = Arc::new(cfg);
    let db = database::connect(&cfg.data_dir).await?;
    let services = Services::new(cfg.clone(), db)
        .await
        .context("init services")?;

    let trusted = match &cfg.trusted_proxy {
        Some(tp) => Some(
            TrustedProxies::new(&tp.header, &tp.cidrs)
                .context("invalid TRUSTED_PROXY_* settings")?,
        ),
        None => None,
    };
    let limiter = Arc::new(RateLimiter::new(trusted));

    let web = match RRStatic::new(WebConfig {
        // 后台页面都在客户端渲染; 登记后其余未知路径返回 404 状态码 (防软 404)
        dynamic_routes: vec!["/admin/*".into()],
        seo_inject: Some(seo::inject(&cfg.base_url)),
        ..WebConfig::new(&cfg.web_dir)
    }) {
        Ok(w) => Some(w),
        Err(e) => {
            tracing::warn!(error = %e, dir = %cfg.web_dir.display(), "frontend build not found, static pages disabled");
            None
        }
    };

    let state = AppState {
        services: services.clone(),
        web,
        limiter: limiter.clone(),
    };
    spawn_background(&services, limiter);
    Ok(App {
        router: router::build(state),
        services,
    })
}

fn spawn_background(s: &Arc<Services>, limiter: Arc<RateLimiter>) {
    preloader::spawn_periodic(s.clone());

    let svc = s.clone();
    s.tasks.spawn(async move {
        let mut tick = tokio::time::interval(STATS_SAVE_INTERVAL);
        loop {
            tokio::select! {
                _ = svc.shutdown.cancelled() => break,
                _ = tick.tick() => svc.call_stats.save_if_dirty().await,
            }
        }
    });

    let svc = s.clone();
    s.tasks.spawn(async move {
        let mut flush = tokio::time::interval(DOMAIN_FLUSH_INTERVAL);
        let mut cleanup = tokio::time::interval(DAILY);
        loop {
            tokio::select! {
                _ = svc.shutdown.cancelled() => break,
                _ = flush.tick() => svc.domain_stats.flush().await,
                _ = cleanup.tick() => match svc.domain_stats.cleanup().await {
                    Ok(n) if n > 0 => tracing::info!(rows = n, "cleaned up old daily domain stats"),
                    Ok(_) => {}
                    Err(e) => tracing::error!(error = %e, "cleanup daily domain stats failed"),
                },
            }
        }
    });

    let svc = s.clone();
    s.tasks.spawn(async move {
        let mut tick = tokio::time::interval(LIMITER_CLEANUP_INTERVAL);
        loop {
            tokio::select! {
                _ = svc.shutdown.cancelled() => break,
                _ = tick.tick() => limiter.cleanup(),
            }
        }
    });
}

/// HTTP 服务停止后调用: 通知后台任务退出并等待, 最后落盘统计、关闭连接池
pub async fn shutdown(s: &Services) {
    s.shutdown.cancel();
    s.tasks.close();
    if tokio::time::timeout(Duration::from_secs(10), s.tasks.wait())
        .await
        .is_err()
    {
        tracing::warn!("background tasks did not finish within 10s");
    }
    s.call_stats.save_if_dirty().await;
    s.domain_stats.flush().await;
    s.db.close().await;
    tracing::info!("shutdown complete");
}
