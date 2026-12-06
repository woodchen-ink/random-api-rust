//! 路由表: `/api/*` 为 JSON 接口, 其余路径交给随机端点 / 前端分流

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::middleware::{from_fn, from_fn_with_state};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use rust_web_utils::resputil;

use crate::handler::error::code;
use crate::handler::{
    AppState, admin_config, admin_connections, admin_endpoints, admin_rules, admin_stats, auth,
    public, random, seo,
};
use crate::middleware::auth::require_admin;
use crate::middleware::rate_limit::limit_api;
use crate::middleware::trace::trace;

const BODY_LIMIT: usize = 1024 * 1024;

pub fn build(state: AppState) -> Router {
    let admin = Router::new()
        .route(
            "/endpoints",
            get(admin_endpoints::list).post(admin_endpoints::create),
        )
        .route("/endpoints/sort-order", put(admin_endpoints::reorder))
        .route(
            "/endpoints/{id}",
            put(admin_endpoints::update).delete(admin_endpoints::delete),
        )
        .route(
            "/endpoints/{id}/data-sources",
            get(admin_endpoints::list_sources).post(admin_endpoints::create_source),
        )
        .route(
            "/data-sources/sync-progress",
            get(admin_endpoints::sync_progress),
        )
        .route(
            "/data-sources/{id}",
            put(admin_endpoints::update_source).delete(admin_endpoints::delete_source),
        )
        .route(
            "/data-sources/{id}/sync",
            post(admin_endpoints::sync_source),
        )
        .route(
            "/url-replace-rules",
            get(admin_rules::list).post(admin_rules::create),
        )
        .route(
            "/url-replace-rules/{id}",
            put(admin_rules::update).delete(admin_rules::delete),
        )
        .route(
            "/connections",
            get(admin_connections::list).post(admin_connections::create),
        )
        .route("/connections/import", post(admin_connections::import))
        .route("/connections/browse", post(admin_connections::browse))
        .route(
            "/connections/{id}",
            put(admin_connections::update).delete(admin_connections::delete),
        )
        .route(
            "/home-config",
            get(admin_config::get_home).put(admin_config::put_home),
        )
        .route("/configs", get(admin_config::list))
        .route(
            "/configs/{key}",
            put(admin_config::put).delete(admin_config::delete),
        )
        .route("/domain-stats", get(admin_stats::overview))
        .route("/domain-stats/paths", get(admin_stats::paths))
        .route("/domain-stats/trend", get(admin_stats::trend))
        .route("/domain-stats/block", put(admin_stats::set_block))
        .route("/blocked-domains", get(admin_stats::blocked))
        .route("/logout", post(auth::logout))
        .route_layer(from_fn_with_state(state.clone(), require_admin))
        // 以下不需要登录
        .route("/oauth/login", get(auth::login))
        .route("/oauth/callback", get(auth::callback))
        .route("/session", get(auth::session));

    let api = Router::new()
        .route("/home", get(public::home))
        .route("/health", get(public::health))
        .nest("/admin", admin)
        .fallback(api_not_found)
        .layer(from_fn_with_state(state.limiter.clone(), limit_api));

    Router::new()
        .route("/robots.txt", get(seo::robots))
        .route("/sitemap.xml", get(seo::sitemap))
        .nest("/api", api)
        .fallback(random::dispatch)
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(from_fn(trace))
        .with_state(state)
}

async fn api_not_found() -> impl IntoResponse {
    resputil::fail_status(404, code::NOT_FOUND, "api not found")
}
