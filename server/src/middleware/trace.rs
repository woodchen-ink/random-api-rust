//! 每个请求一个 tracing span, 携带 trace_id; 响应头回写 `X-Trace-Id` 便于排查

use axum::extract::Request;
use axum::http::HeaderValue;
use axum::middleware::Next;
use axum::response::Response;
use rand::RngExt;
use tracing::Instrument;

pub async fn trace(req: Request, next: Next) -> Response {
    let trace_id = format!("{:016x}", rand::rng().random::<u64>());
    let span = tracing::info_span!("request", trace_id = %trace_id, method = %req.method(), path = %req.uri().path());
    let mut resp = next.run(req).instrument(span).await;
    if let Ok(v) = HeaderValue::from_str(&trace_id) {
        resp.headers_mut().insert("x-trace-id", v);
    }
    resp
}
