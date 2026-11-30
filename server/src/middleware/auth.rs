//! 管理端鉴权: 校验会话 Cookie; 写操作额外做 CSRF double-submit 校验

use axum::extract::{Request, State};
use axum::http::Method;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use rust_web_utils::cookieutil;

use crate::handler::AppState;
use crate::handler::error::ApiError;

pub const SESSION_COOKIE: &str = "ra_session";

pub async fn require_admin(State(app): State<AppState>, mut req: Request, next: Next) -> Response {
    let user = cookieutil::cookie_value(req.headers(), SESSION_COOKIE)
        .and_then(|t| app.services.auth.verify(t));
    let Some(user) = user else {
        return ApiError::Unauthorized.into_response();
    };
    let safe = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if !safe && !cookieutil::validate_csrf(req.headers()) {
        return ApiError::Csrf.into_response();
    }
    req.extensions_mut().insert(user);
    next.run(req).await
}
