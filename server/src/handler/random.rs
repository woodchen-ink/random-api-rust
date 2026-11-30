//! 随机端点与前端页面的分流。
//!
//! 所有未被 `/api` 路由命中的请求进入 [`dispatch`]: 路径正好是启用的端点 → 随机跳转; 否则交给前端静态产物。
//! 随机端点依次经过: 仅限浏览器 → Referer 黑名单 → 按 IP 限流 → 记录来源统计 → 解析并 302。
//! 响应是纯文本 / 跳转 (被 `<img>` 等直接引用), 不走 JSON 包装。

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, LOCATION, REFERER, RETRY_AFTER};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use rust_web_utils::{iputil, uautil};

use super::AppState;
use crate::service::domain_stats::extract_domain;
use crate::service::random::ResolveError;

const RESOLVE_TIMEOUT: Duration = Duration::from_secs(10);

pub async fn dispatch(
    State(app): State<AppState>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let path = req.uri().path().trim_start_matches('/').to_owned();
    let is_endpoint = !path.is_empty()
        && app
            .services
            .catalog
            .snapshot()
            .active_by_url(&path)
            .is_some();
    if is_endpoint {
        let headers = req.headers().clone();
        return serve_random(&app, remote, &headers, &path).await;
    }
    match &app.web {
        Some(web) => web.handle(req).await.map(Body::new),
        None => text(StatusCode::NOT_FOUND, "404 page not found"),
    }
}

async fn serve_random(
    app: &AppState,
    remote: SocketAddr,
    headers: &HeaderMap,
    path: &str,
) -> Response {
    if !uautil::is_browser(headers) {
        return text(StatusCode::FORBIDDEN, "Browser access only");
    }
    let referer = headers.get(REFERER).and_then(|v| v.to_str().ok());
    let domain = extract_domain(referer);
    let s = &app.services;
    if s.domain_stats.is_blocked(&domain) {
        return text(StatusCode::FORBIDDEN, "Referer host has been blocked");
    }
    if let Err(retry_after) = app.limiter.check(headers, remote.ip()) {
        let mut resp = text(StatusCode::TOO_MANY_REQUESTS, "Too many requests");
        if let Ok(v) = HeaderValue::from_str(&retry_after.as_secs().max(1).to_string()) {
            resp.headers_mut().insert(RETRY_AFTER, v);
        }
        return resp;
    }
    s.domain_stats.record(domain, &format!("/{path}"));

    let started = Instant::now();
    let result = tokio::time::timeout(RESOLVE_TIMEOUT, s.resolver.resolve(path)).await;
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    s.metrics.observe_latency(elapsed_ms);
    let client_ip = iputil::client_ip(headers, Some(remote.ip()));

    match result {
        Ok(Ok(target)) => {
            s.call_stats.increment(path);
            tracing::info!(path, ip = %client_ip, referer = referer.unwrap_or(""), elapsed_ms, target = %target, "random redirect");
            redirect(&target)
        }
        Ok(Err(ResolveError::EndpointNotFound)) => {
            text(StatusCode::NOT_FOUND, "endpoint not found")
        }
        Ok(Err(ResolveError::Unavailable(reason))) => {
            tracing::warn!(path, ip = %client_ip, %reason, "random endpoint unavailable");
            text(
                StatusCode::SERVICE_UNAVAILABLE,
                "no url available, please retry later",
            )
        }
        Err(_) => {
            tracing::warn!(path, ip = %client_ip, "random resolve timeout");
            text(StatusCode::GATEWAY_TIMEOUT, "request timeout")
        }
    }
}

fn redirect(target: &str) -> Response {
    let Ok(location) = HeaderValue::from_str(target) else {
        tracing::error!(target, "random target is not a valid header value");
        return text(StatusCode::BAD_GATEWAY, "invalid target url");
    };
    let mut resp = StatusCode::FOUND.into_response();
    let h = resp.headers_mut();
    h.insert(LOCATION, location);
    // 每次都应得到新的随机结果, 禁止浏览器与 CDN 缓存跳转
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn text(status: StatusCode, msg: &'static str) -> Response {
    let mut resp = (status, format!("{msg}\n")).into_response();
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}
