//! 按客户端 IP 的令牌桶限流 (每秒 20, 突发 40, 与 Go 版一致), 只用于随机端点与 `/api`, 不碰静态资源

use std::net::IpAddr;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::HeaderMap;
use axum::http::header::RETRY_AFTER;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use governor::clock::{Clock, DefaultClock};
use governor::{DefaultKeyedRateLimiter, Quota};
use rust_web_utils::iputil::{self, TrustedProxies};
use rust_web_utils::resputil;

use crate::handler::error::code;

const PER_SECOND: u32 = 20;
const BURST: u32 = 40;

pub struct RateLimiter {
    limiter: DefaultKeyedRateLimiter<IpAddr>,
    trusted: Option<TrustedProxies>,
}

impl RateLimiter {
    pub fn new(trusted: Option<TrustedProxies>) -> Self {
        let quota = Quota::per_second(NonZeroU32::new(PER_SECOND).unwrap_or(NonZeroU32::MIN))
            .allow_burst(NonZeroU32::new(BURST).unwrap_or(NonZeroU32::MIN));
        Self {
            limiter: DefaultKeyedRateLimiter::keyed(quota),
            trusted,
        }
    }

    /// 限流键: 配置了可信代理时按信任边界取 IP; 否则与 Go 版一致按常见转发头取, 取不到合法 IP 用直连地址
    fn key(&self, headers: &HeaderMap, remote: IpAddr) -> IpAddr {
        match &self.trusted {
            Some(tp) => tp.client_ip(headers, remote),
            None => iputil::client_ip(headers, Some(remote))
                .parse::<IpAddr>()
                .map(|ip| ip.to_canonical())
                .unwrap_or(remote),
        }
    }

    /// 通过返回 `Ok`; 超限返回建议的等待时长
    pub fn check(&self, headers: &HeaderMap, remote: IpAddr) -> Result<(), Duration> {
        let key = self.key(headers, remote);
        self.limiter
            .check_key(&key)
            .map_err(|not_until| not_until.wait_time_from(DefaultClock::default().now()))
    }

    /// 清理长时间未活动的 IP, 防止内存随访客数增长
    pub fn cleanup(&self) {
        self.limiter.retain_recent();
        self.limiter.shrink_to_fit();
    }
}

/// `/api` 路由组的限流中间件
pub async fn limit_api(
    State(limiter): State<Arc<RateLimiter>>,
    ConnectInfo(remote): ConnectInfo<std::net::SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    match limiter.check(req.headers(), remote.ip()) {
        Ok(()) => next.run(req).await,
        Err(wait) => {
            let mut resp =
                resputil::fail_status(429, code::RATE_LIMITED, "too many requests").into_response();
            if let Ok(v) = wait.as_secs().max(1).to_string().parse() {
                resp.headers_mut().insert(RETRY_AFTER, v);
            }
            resp
        }
    }
}
