//! 服务层错误到对外 `{ code, data, msg }` 的统一映射; 原始原因只进日志

use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Request};
use axum::response::{IntoResponse, Response};
use rust_web_utils::resputil;
use serde::de::DeserializeOwned;

use crate::service::error::ServiceError;

pub mod code {
    pub const INVALID_REQUEST: i32 = 40001;
    pub const UNAUTHORIZED: i32 = 40101;
    pub const CSRF_FAILED: i32 = 40301;
    pub const NOT_FOUND: i32 = 40401;
    pub const CONFLICT: i32 = 40901;
    pub const RATE_LIMITED: i32 = 42901;
    pub const INTERNAL: i32 = 50001;
    pub const UPSTREAM_FAILED: i32 = 50201;
}

#[derive(Debug)]
pub enum ApiError {
    Service(ServiceError),
    BadBody(String),
    Unauthorized,
    Csrf,
}

impl From<ServiceError> for ApiError {
    fn from(e: ServiceError) -> Self {
        Self::Service(e)
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        Self::Service(ServiceError::Db(e))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, msg): (u16, i32, std::borrow::Cow<'static, str>) = match self {
            Self::Service(ServiceError::Invalid(m)) => (400, code::INVALID_REQUEST, m.into()),
            Self::Service(ServiceError::NotFound(m)) => (404, code::NOT_FOUND, m.into()),
            Self::Service(ServiceError::Conflict(m)) => (409, code::CONFLICT, m.into()),
            Self::Service(ServiceError::Upstream(reason)) => {
                tracing::warn!(%reason, "upstream failed");
                (
                    502,
                    code::UPSTREAM_FAILED,
                    "upstream data source failed".into(),
                )
            }
            Self::Service(ServiceError::Db(e)) => {
                tracing::error!(error = %e, "database error");
                (500, code::INTERNAL, "internal error".into())
            }
            Self::BadBody(reason) => {
                tracing::debug!(%reason, "bad request body");
                (400, code::INVALID_REQUEST, "invalid request body".into())
            }
            Self::Unauthorized => (401, code::UNAUTHORIZED, "login required".into()),
            Self::Csrf => (403, code::CSRF_FAILED, "csrf token invalid".into()),
        };
        resputil::fail_status(status, code, msg).into_response()
    }
}

pub type ApiResult<T> = Result<resputil::Response<T>, ApiError>;

/// JSON 请求体提取器; 解析失败统一返回 40001, 不把 serde 原始报错回给前端
pub struct Json<T>(pub T);

impl<S, T> FromRequest<S> for Json<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match axum::Json::<T>::from_request(req, state).await {
            Ok(axum::Json(v)) => Ok(Self(v)),
            Err(e) => Err(ApiError::BadBody(rejection_reason(e))),
        }
    }
}

fn rejection_reason(e: JsonRejection) -> String {
    e.body_text()
}
