//! 服务层错误; 到对外 `{ code, data, msg }` 的映射集中在 `handler::error`

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    /// 请求参数不合法; 内容为对外英文短语
    #[error("invalid input: {0}")]
    Invalid(&'static str),
    #[error("not found: {0}")]
    NotFound(&'static str),
    /// 违反唯一约束 (端点名称 / 路径重复)
    #[error("conflict: {0}")]
    Conflict(&'static str),
    /// 上游数据源请求失败; 原因只进日志
    #[error("upstream failed: {0}")]
    Upstream(String),
    #[error("database: {0}")]
    Db(#[from] sqlx::Error),
}

pub type ServiceResult<T> = Result<T, ServiceError>;

impl ServiceError {
    /// SQLite 唯一约束冲突转为 Conflict, 其它数据库错误原样保留
    pub fn from_write(err: sqlx::Error, conflict_msg: &'static str) -> Self {
        if let sqlx::Error::Database(db) = &err
            && db.is_unique_violation()
        {
            return Self::Conflict(conflict_msg);
        }
        Self::Db(err)
    }
}
