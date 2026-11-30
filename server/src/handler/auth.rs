//! CZL Connect 登录流程与会话接口

use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::header::{CACHE_CONTROL, LOCATION};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use rust_web_utils::cookieutil::{self, Options, SameSite};
use rust_web_utils::resputil;
use serde::{Deserialize, Serialize};

use super::AppState;
use super::error::ApiError;
use crate::middleware::auth::SESSION_COOKIE;
use crate::service::auth::{SESSION_TTL, SessionUser};

const STATE_COOKIE: &str = "ra_oauth_state";
const STATE_TTL: Duration = Duration::from_secs(600);

fn cookie_opts(app: &AppState, max_age: Option<Duration>) -> Options {
    Options {
        secure: app.services.cfg.secure_cookie(),
        // 回调是从 connect.czl.net 发起的顶层跳转, Lax 才能带上 state Cookie
        same_site: SameSite::Lax,
        max_age,
        ..Options::default()
    }
}

/// 302 到站内地址; 登录相关跳转一律不缓存
fn redirect(headers: HeaderMap, to: &str) -> Response {
    let mut resp = (StatusCode::FOUND, headers).into_response();
    if let Ok(v) = HeaderValue::from_str(to) {
        resp.headers_mut().insert(LOCATION, v);
    }
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

/// GET /api/admin/oauth/login — 生成 state 并跳转到 CZL Connect 授权页
pub async fn login(State(app): State<AppState>) -> Response {
    let Ok(state) = cookieutil::new_csrf_token() else {
        return redirect(HeaderMap::new(), "/admin?error=internal");
    };
    let url = match app.services.auth.authorize_url(&state) {
        Ok(u) => u,
        Err(e) => {
            tracing::error!(error = %e, "oauth login unavailable");
            return redirect(HeaderMap::new(), "/admin?error=oauth_not_configured");
        }
    };
    let mut headers = HeaderMap::new();
    if let Err(e) = cookieutil::set_auth(
        &mut headers,
        STATE_COOKIE,
        &state,
        &cookie_opts(&app, Some(STATE_TTL)),
    ) {
        tracing::error!(error = %e, "set oauth state cookie failed");
        return redirect(HeaderMap::new(), "/admin?error=internal");
    }
    redirect(headers, &url)
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// GET /api/admin/oauth/callback — 校验 state, 换取用户信息, 下发会话与 CSRF Cookie
pub async fn callback(
    State(app): State<AppState>,
    req_headers: HeaderMap,
    Query(q): Query<CallbackQuery>,
) -> Response {
    let mut headers = HeaderMap::new();
    let _ = cookieutil::clear(&mut headers, STATE_COOKIE, &cookie_opts(&app, None));

    if let Some(err) = q.error.as_deref().filter(|e| !e.is_empty()) {
        tracing::info!(error = err, "oauth authorization denied");
        return redirect(headers, "/admin?error=oauth_denied");
    }
    let expected = cookieutil::cookie_value(&req_headers, STATE_COOKIE).unwrap_or_default();
    let state_ok = !expected.is_empty() && q.state.as_deref() == Some(expected);
    let Some(code) = q.code.filter(|c| !c.is_empty() && state_ok) else {
        tracing::warn!(state_ok, "oauth callback rejected");
        return redirect(headers, "/admin?error=oauth_state");
    };

    let user = match app.services.auth.login(&code).await {
        Ok(u) => u,
        Err(e) => {
            tracing::warn!(error = %e, "oauth login failed");
            return redirect(headers, "/admin?error=oauth_failed");
        }
    };
    let session = app.services.auth.issue(&user);
    let opts = cookie_opts(&app, Some(SESSION_TTL));
    let set = cookieutil::set_auth(&mut headers, SESSION_COOKIE, &session, &opts).and_then(|()| {
        let csrf = cookieutil::new_csrf_token()?;
        cookieutil::set_csrf(&mut headers, &csrf, &opts)
    });
    if let Err(e) = set {
        tracing::error!(error = %e, "set session cookie failed");
        return redirect(headers, "/admin?error=internal");
    }
    tracing::info!(user_id = user.id, username = %user.username, "admin login");
    redirect(headers, "/admin")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    id: i64,
    username: String,
    nickname: String,
    avatar: String,
}

/// GET /api/admin/session — 当前登录用户; 缺少 CSRF Cookie 时补发
pub async fn session(State(app): State<AppState>, req_headers: HeaderMap) -> Response {
    let user: Option<SessionUser> = cookieutil::cookie_value(&req_headers, SESSION_COOKIE)
        .and_then(|t| app.services.auth.verify(t));
    let Some(user) = user else {
        return ApiError::Unauthorized.into_response();
    };
    let mut headers = HeaderMap::new();
    if cookieutil::cookie_value(&req_headers, cookieutil::DEFAULT_CSRF_COOKIE)
        .is_none_or(str::is_empty)
        && let Ok(csrf) = cookieutil::new_csrf_token()
    {
        let _ = cookieutil::set_csrf(&mut headers, &csrf, &cookie_opts(&app, Some(SESSION_TTL)));
    }
    let body = resputil::ok(SessionView {
        id: user.id,
        username: user.username,
        nickname: user.nickname,
        avatar: user.avatar,
    });
    (headers, body).into_response()
}

/// POST /api/admin/logout
pub async fn logout(State(app): State<AppState>) -> Response {
    let mut headers = HeaderMap::new();
    let opts = cookie_opts(&app, None);
    let _ = cookieutil::clear(&mut headers, SESSION_COOKIE, &opts);
    let _ = cookieutil::clear(&mut headers, cookieutil::DEFAULT_CSRF_COOKIE, &opts);
    (headers, resputil::ok(serde_json::json!({}))).into_response()
}
