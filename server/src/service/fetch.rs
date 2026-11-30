//! 各类数据源的拉取实现; 每个子模块只负责"给配置, 返回 URL 列表", 不碰缓存与数据库

pub mod api;
pub mod lankong;
pub mod manual;
pub mod s3;

/// 拉取失败的原因, 只进日志, 不对外
pub type FetchResult<T> = Result<T, String>;
