//! 公开接口: 首页聚合数据与健康检查

use axum::extract::State;
use rust_web_utils::resputil::{self, Response};
use serde::Serialize;

use super::AppState;
use crate::model::SourceType;
use crate::service::settings::{DEFAULT_HOMEPAGE, HOMEPAGE_CONTENT};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeView {
    /// 首页 Markdown 正文
    content: String,
    /// 服务起始时间 (环境变量 SERVICE_START_TIME 原样透传), 未配置为 null
    service_start_time: Option<String>,
    /// 首页可见端点的今日调用合计
    today_calls_total: i64,
    system: SystemView,
    endpoints: Vec<HomeEndpoint>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SystemView {
    started_at: String,
    uptime_seconds: u64,
    num_cpu: usize,
    active_tasks: usize,
    average_latency_ms: f64,
    memory_bytes: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HomeEndpoint {
    name: String,
    url: String,
    description: String,
    today_calls: i64,
    total_calls: i64,
    /// 可随机的 URL 数: 列表型取缓存数量, 实时类型 (API / 引用端点) 每个计 1
    total_urls: usize,
}

/// GET /api/home — 首页一次性取全: 正文、运行指标、首页可见端点及其统计
pub async fn home(State(app): State<AppState>) -> Response<HomeView> {
    let s = &app.services;
    let content = s.settings.get_or(HOMEPAGE_CONTENT, DEFAULT_HOMEPAGE).await;
    let snap = s.catalog.snapshot();
    let endpoints = snap
        .ordered
        .iter()
        .filter(|e| e.is_active && e.show_on_homepage)
        .map(|e| {
            let calls = s.call_stats.get(&e.url);
            let total_urls = e
                .sources
                .iter()
                .map(|src| match src.kind {
                    SourceType::ApiGet | SourceType::ApiPost | SourceType::Endpoint => 1,
                    _ => s.cache.len_of(src.id).unwrap_or(0),
                })
                .sum();
            HomeEndpoint {
                name: e.name.clone(),
                url: e.url.clone(),
                description: e.description.clone(),
                today_calls: calls.today,
                total_calls: calls.total,
                total_urls,
            }
        })
        .collect::<Vec<HomeEndpoint>>();
    let today_calls_total = endpoints.iter().map(|e| e.today_calls).sum();
    let m = s.metrics.snapshot();
    resputil::ok(HomeView {
        content,
        service_start_time: s.cfg.service_start_time.clone(),
        today_calls_total,
        system: SystemView {
            started_at: m.started_at.to_rfc3339(),
            uptime_seconds: m.uptime_secs,
            num_cpu: m.num_cpu,
            active_tasks: m.active_tasks,
            average_latency_ms: (m.average_latency_ms * 100.0).round() / 100.0,
            memory_bytes: m.memory_bytes,
        },
        endpoints,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthView {
    status: &'static str,
    timestamp: i64,
    endpoints_total: usize,
    endpoints_active: usize,
    cached_sources: usize,
    cached_urls: usize,
}

/// GET /api/health
pub async fn health(State(app): State<AppState>) -> Response<HealthView> {
    let s = &app.services;
    let snap = s.catalog.snapshot();
    let (cached_sources, cached_urls) = s.cache.stats();
    resputil::ok(HealthView {
        status: "healthy",
        timestamp: chrono::Utc::now().timestamp(),
        endpoints_total: snap.ordered.len(),
        endpoints_active: snap.ordered.iter().filter(|e| e.is_active).count(),
        cached_sources,
        cached_urls,
    })
}
